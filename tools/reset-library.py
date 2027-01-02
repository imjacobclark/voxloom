"""Reset a quiesced Voxloom catalogue and its owned integration artifacts."""
import fcntl
import hashlib
import importlib.util
import json
import os
import re
import shutil
import sqlite3
import sys
import tempfile
import time
import uuid
from contextlib import closing
from pathlib import Path
from urllib.error import HTTPError
from urllib.parse import quote, urlencode
from urllib.request import Request, urlopen


UUID = re.compile(r'[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}')
EPISODE = re.compile(r'voxloom-' + UUID.pattern + r'(?:-\d+)?$')
AUDIO = {'m4b', 'm4a', 'mp3', 'flac', 'opus', 'wav', 'ogg'}


class Api:
    def __init__(self, base, token=None):
        self.base = base.rstrip('/')
        self.token = token

    def request(self, path, method='GET', body=None, headers=None):
        hdr = {'Content-Type': 'application/json', **(headers or {})}
        if self.token:
            hdr['Authorization'] = 'Bearer ' + self.token
        request = Request(self.base + path, method=method, headers=hdr, data=json.dumps(body).encode() if body is not None else None)
        try:
            with urlopen(request, timeout=900 if method == 'DELETE' else 300) as response:
                raw = response.read()
                return json.loads(raw) if method == 'GET' and raw else None
        except HTTPError as error:
            if error.code == 404 and method in ('GET', 'DELETE'):
                return None
            raise

    def delete(self, path):
        for attempt in range(3):
            if self.request(path) is None:
                return
            try:
                self.request(path, 'DELETE')
            except (TimeoutError, OSError):
                if attempt == 2:
                    raise
                time.sleep(5)
        if self.request(path) is not None:
            raise RuntimeError(f'Item remains after deletion: {path}')


def save(path, value):
    partial = path.with_suffix('.partial')
    partial.write_text(json.dumps(value))
    partial.replace(path)


def download(api, endpoint, destination):
    request = Request(api.base + endpoint, headers={'Authorization': 'Bearer ' + api.token})
    with urlopen(request, timeout=900) as response, destination.open('wb') as output:
        shutil.copyfileobj(response, output)


def audit_published_audiobooks(bookorbit, shelf, db, work, archive, libraries, progress, scope=None):
    """Preserve independent evidence from published audio before the destructive reset."""
    verify_url = os.getenv('VOXLOOM_RESET_VERIFY_URL')
    if not verify_url:
        return
    def load_helper(name, filename):
        spec = importlib.util.spec_from_file_location(name, Path(os.environ['VOXLOOM_PRODUCTION_TOOLS']) / filename)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        return module
    extraction = load_helper('chapter_extraction', 'extract-epub-chapters.py')
    quality = load_helper('audiobook_quality', 'audiobook-production.py')
    report_path = archive / 'published-audiobook-audit.json'
    reports = json.loads(report_path.read_text()) if report_path.exists() else {}
    query = 'SELECT media.body, books.external_id FROM media JOIN books ON media.book_id=books.id'
    if scope:
        query += ' WHERE books.source=? AND books.external_id=?'
    for body, external in db.execute(query, scope or ()):
        media = json.loads(body)
        published = media['published']
        item_id = published.get('target_item_id')
        if media['kind'] != 'audiobook' or published.get('target') != 'audiobookshelf' or not item_id or item_id in reports:
            continue
        item = shelf.request(f'/api/items/{item_id}?expanded=1')
        if not item:
            reports[item_id] = {'status':'unavailable', 'reason':'Published library item no longer exists'}
            save(report_path, reports)
            continue
        if item.get('libraryId') != libraries[0]:
            raise RuntimeError('Refusing to audit a recording outside the Voxloom audiobook library')
        progress('Auditing existing audiobook: ' + str(item.get('media', {}).get('metadata', {}).get('title', item_id)))
        trace_dir = work / '.pipeline-traces' / media['job_id']
        traces = sorted((json.loads(path.read_text()) for path in trace_dir.glob('*.json')), key=lambda step: step.get('started_at', ''))
        previous = [step.get('output') for step in traces if step.get('stage', '').startswith('Audiobook chapter ') and step.get('status') == 'completed']
        mastered = next((step.get('output') for step in reversed(traces) if step.get('stage') == 'Audiobook mastering'), None)
        if mastered and mastered.get('production_version', 0) >= 4 and previous and all(chapter.get('passed') for chapter in previous):
            reports[item_id] = {'status':'previously_verified', 'mastering':mastered, 'chapters':previous}
            save(report_path, reports)
            continue
        submitted = ' '.join(str(step.get('prompt') or '') for step in traces if step.get('stage') == 'Audiobook speech passage' and step.get('status') == 'completed')
        with tempfile.TemporaryDirectory(dir=archive) as directory:
            directory = Path(directory)
            source_text = ''
            source_status = 'unavailable'
            if re.fullmatch(r'\d+:\d+', external):
                book = bookorbit.request('/api/v1/books/' + external.split(':')[1]) or {}
                ebook = next((file for file in book.get('files', []) if file.get('format') == 'epub'), None)
                if ebook:
                    epub = directory / 'source.epub'
                    download(bookorbit, f'/api/v1/books/files/{ebook["id"]}/download', epub)
                    chapters, _ = extraction.extract(epub)
                    source_text = '\n\n'.join(chapter[2] for chapter in chapters)
                    source_status = 'current_bookorbit_epub'
            actual, duration, chapter_count = [], 0.0, 0
            for index, audio in enumerate(item.get('media', {}).get('audioFiles', [])):
                path = directory / f'audio-{index}'
                download(shelf, f'/api/items/{item_id}/file/{audio["ino"]}/download', path)
                probe = quality.probe_audio(os.environ['VOXLOOM_FFPROBE'], path)
                length = float(probe['format']['duration'])
                duration += length
                chapter_count += len(probe.get('chapters', []))
                actual.append(quality.transcribe_interval(os.environ['VOXLOOM_FFMPEG'], verify_url, path, 0, length, directory/'verification.wav'))
            if not actual:
                raise RuntimeError('Published audiobook has no accessible audio files for verification')
            source, planned, heard = quality.words(source_text), quality.words(submitted), quality.words(' '.join(actual))
            reports[item_id] = {'status':'audited', 'source_status':source_status,'job_id':media['job_id'],
                                'duration_seconds':round(duration,3),'chapter_count':chapter_count,
                                'source_to_submitted':quality.alignment(source,planned),
                                'submitted_to_audio':quality.alignment(planned,heard),
                                'source_to_audio':quality.alignment(source,heard),
                                'audio_words_per_minute':round(len(heard)*60/duration,1) if duration else None,
                                'actual_transcript':' '.join(actual)}
            save(report_path, reports)


def remove(path):
    if path.is_symlink():
        path.unlink()
    elif path.is_dir():
        shutil.rmtree(path)


def clear_pipeline_traces(work):
    traces = work / '.pipeline-traces'
    if traces.is_dir():
        for path in traces.iterdir():
            remove(path)


def notebook_inventory(notebook, db, state, identity_filter=None):
    known = {f'Voxloom ebook {source}:{external}': title for source, external, title in db.execute('SELECT source,external_id,title FROM books')}
    links = {}
    for cache in (state / 'notebook-links').glob('*.json'):
        link = json.loads(cache.read_text())
        links[link['notebook_id']] = link
    notebooks = notebook.request('/notebooks')
    managed = [(n, n.get('voxloom_identity') or (n.get('description') or '').split('\n')[0]) for n in notebooks]
    managed = [(n, identity) for n, identity in managed if identity.startswith('Voxloom ebook ')]
    if identity_filter is not None:
        managed = [(n, identity) for n, identity in managed if identity == identity_filter]
    managed_ids = {n['id'] for n, _ in managed}
    inventory = {'sources': [], 'detach': [], 'notes': []}
    if identity_filter is not None:
        inventory['notebooks'] = sorted(managed_ids)
    # Source detail can fail if an old embedding command is already missing.
    # The list endpoint still returns associations through each notebook.
    sources_by_notebook = {}
    associations = {}
    for n in notebooks:
        notebook_id = n['id']
        sources_by_notebook[notebook_id] = []
        offset = 0
        while True:
            sources = notebook.request('/sources?' + urlencode({'notebook_id': notebook_id, 'limit': 100, 'offset': offset})) or []
            sources_by_notebook[notebook_id].extend(sources)
            for source in sources:
                associations.setdefault(source['id'], set()).add(notebook_id)
            if len(sources) < 100:
                break
            offset += 100
    for n, identity in managed:
        notebook_id = n['id']
        link = links.get(notebook_id, {})
        source_ids = set(link.get('external_source_ids', [])) | set(link.get('external_source_refs', {}).values())
        if link.get('source_id'):
            source_ids.add(link['source_id'])
        title = known.get(identity, n['name'])
        for source in sources_by_notebook[notebook_id]:
            source_id = source['id']
            basename = Path((source.get('asset') or {}).get('file_path') or '').name
            legacy = source.get('title') in (title, title + ' — Ebook source') and re.fullmatch(r'ebook(?: \(\d+\))?\.txt', basename)
            if source_id not in source_ids and not legacy:
                continue
            if associations[source_id] - managed_ids:
                inventory['detach'].append([notebook_id, source_id])
            else:
                inventory['sources'].append(source_id)
        for note in notebook.request('/notes?' + urlencode({'notebook_id': notebook_id})) or []:
            title = note.get('title') or ''
            chapter = re.fullmatch(r'Voxloom chapter \d+ — .+ \[[0-9a-f]{12}\]', title)
            podcast = title.startswith('Voxloom podcast — ') and EPISODE.fullmatch(title.removeprefix('Voxloom podcast — '))
            if note['id'] in link.get('research_note_ids', []) or (note.get('note_type') == 'ai' and (chapter or podcast)):
                inventory['notes'].append(note['id'])
    inventory['sources'] = sorted(set(inventory['sources']))
    inventory['notes'] = sorted(set(inventory['notes']))
    return inventory


def media_inventory(bookorbit, shelf, db, state, libraries, output_dirs, scope=None):
    # Record only matching generated ABS items and BookOrbit editions registered
    # by the publisher. Existing manually linked audio is preserved.
    spec = importlib.util.spec_from_file_location('linker', os.environ.get('VOXLOOM_LINKER', str(Path(__file__).with_name('bookorbit-link-audiobooks.py'))))
    linker = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(linker)
    items = set()
    editions = set()
    linked = json.loads((state / 'bookorbit-editions.json').read_text()) if (state / 'bookorbit-editions.json').exists() else {}
    query = 'SELECT media.body,books.external_id FROM media JOIN books ON media.book_id=books.id'
    rows = db.execute(query) if scope is None else db.execute(query + ' WHERE books.source=? AND books.external_id=?', scope)
    for body, external in rows:
        media = json.loads(body)
        published = media['published']
        if published.get('target') != 'audiobookshelf' or not published.get('target_item_id'):
            continue
        item_id = published['target_item_id']
        item = shelf.request(f'/api/items/{item_id}?expanded=1')
        if item is None:
            continue
        kind = media['kind']
        expected = libraries[0] if kind == 'audiobook' else libraries[1]
        if item.get('libraryId') != expected:
            raise RuntimeError('Published item is outside configured Voxloom libraries')
        items.add(item_id)
        if kind != 'audiobook' or not re.fullmatch(r'\d+:\d+', external):
            continue
        original = int(external.split(':')[1])
        book = bookorbit.request(f'/api/v1/books/{original}') or {}
        members = [member.get('bookId', member.get('id')) for member in book.get('linkedBooks', [])]
        owned = set(linked.get(str(original), []))
        # The server renames uploads. For pre-manifest editions compare the
        # exact generated ABS file hash and size to the linked audio file.
        hashes = set()
        if any(isinstance(edition, int) and edition not in owned and edition != original for edition in members):
            with tempfile.TemporaryDirectory() as directory:
                for audio in item.get('media', {}).get('audioFiles', []):
                    request = Request(shelf.base + f'/api/items/{item_id}/file/{audio["ino"]}/download', headers={'Authorization': 'Bearer ' + shelf.token})
                    target = Path(directory) / 'audio'
                    with urlopen(request, timeout=900) as response, target.open('wb') as output:
                        shutil.copyfileobj(response, output)
                    hashes.add((linker.fingerprint(target), target.stat().st_size))
        for edition in members:
            if not isinstance(edition, int) or edition == original:
                continue
            detail = bookorbit.request(f'/api/v1/books/{edition}') or {}
            files = detail.get('files', [])
            if files and all(f.get('format') in AUDIO for f in files) and (edition in owned or all((f.get('fileHash'), f.get('sizeBytes')) in hashes for f in files)):
                editions.add(edition)
    # A configured dedicated output directory also contains uploads interrupted
    # before a catalogue row was committed. Keep unrelated library paths intact.
    for library, directory in zip(libraries, output_dirs):
        page = 0
        while True:
            result = shelf.request(f'/api/libraries/{library}/items?limit=100&page={page}') or {'results': []}
            for item in result['results']:
                if not item.get('path'):
                    item = shelf.request(f'/api/items/{item["id"]}?expanded=1') or {}
                if item.get('path') and Path(item['path']).is_relative_to(directory) and Path(item['path']) != Path(directory):
                    items.add(item['id'])
            if len(result['results']) < 100:
                break
            page += 1
    for original, owned in linked.items():
        if scope is not None and original != scope[1].split(':')[1]:
            continue
        for edition in owned:
            if edition == int(original):
                continue
            detail = bookorbit.request(f'/api/v1/books/{edition}') or {}
            files = detail.get('files', [])
            if files and all(f.get('format') in AUDIO for f in files):
                editions.add(edition)
    return {'abs': sorted(items), 'bookorbit': sorted(editions)}


def clean_notebook(notebook, state, managed, jobs=None):
    body = {'sources': managed['sources'], 'notes': managed['notes']}
    if jobs is not None:
        body['jobs'] = jobs
    notebook.request('/voxloom/reset', 'POST', body, {'X-Voxloom-Reset-Token': (state / 'reset-auth/key').read_text().strip()})
    for notebook_id, source_id in managed['detach']:
        notebook.request(f'/notebooks/{quote(notebook_id, safe="")}/sources/{quote(source_id, safe="")}', 'DELETE')
    for source_id in managed['sources']:
        notebook.delete('/sources/' + quote(source_id, safe=''))
    for note in managed['notes']:
        notebook.delete('/notes/' + quote(note, safe=''))


def clean_media(bookorbit, shelf, media):
    for edition in media['bookorbit']:
        endpoint = f'/api/v1/books/{edition}'
        if bookorbit.request(endpoint) is not None:
            bookorbit.request(endpoint + '/link', 'DELETE')
            bookorbit.request('/api/v1/books', 'DELETE', {'bookIds': [edition]})
        if bookorbit.request(endpoint) is not None:
            raise RuntimeError('Generated BookOrbit edition was not removed')
    for item in media['abs']:
        endpoint = f'/api/items/{item}'
        if shelf.request(endpoint) is not None:
            shelf.request(endpoint + '?hard=1', 'DELETE')
        if shelf.request(endpoint) is not None:
            raise RuntimeError('Generated Audiobookshelf item was not removed')


def reconcile_article(config):
    """Replace just one generated Linkding revision using a durable inventory."""
    from zipfile import ZipFile
    import xml.etree.ElementTree as ET
    state, work = Path(config['state']), Path(config['work'])
    directory = Path(config['linkding_dir'])
    id = config['replacement_id']
    if not isinstance(id, int) or id < 1:
        raise ValueError('Invalid bookmark ID')
    path = directory / 'replacements' / f'{id}.json'
    with (directory / 'import.lock').open('a') as imports_lock, (state / 'bookorbit-editions.lock').open('a') as link_lock:
        fcntl.flock(imports_lock, fcntl.LOCK_EX)
        fcntl.flock(link_lock, fcntl.LOCK_EX)
        request = json.loads(path.read_text())
        revision, previous, article = request['revision'], request['previous'], request['article']
        if request['id'] != id or not re.fullmatch(r'[0-9a-f]{64}', revision) or request['file'] != f'Linkding-{id}-{revision[:16]}.epub':
            raise ValueError('Invalid replacement request')
        if request['state'] in ('published', 'completed'):
            return
        request['state'] = 'running'
        save(path, request)
        try:
            imports_path = directory / 'bookorbit-imports.json'
            imports = {entry['id']: entry for entry in json.loads(imports_path.read_text())}
            if imports.get(id, {}).get('revision') == revision and imports[id]['book_id'] != previous['book_id']:
                request['new_book_id'] = imports[id]['book_id']
                request['state'] = 'published'
                save(path, request)
                return
            if imports.get(id) != previous:
                raise RuntimeError('Import mapping changed before replacement')
            epub = directory / 'epubs' / request['file']
            with ZipFile(epub) as package:
                if package.testzip() is not None:
                    raise RuntimeError('Staged replacement EPUB is corrupt')
                ET.fromstring(package.read('EPUB/package.opf'))
                opf = ET.fromstring(package.read('EPUB/package.opf'))
                ns = {'opf': 'http://www.idpf.org/2007/opf'}
                hrefs = {item.get('id'): item.get('href') for item in opf.findall('opf:manifest/opf:item', ns)}
                for ref in opf.findall('opf:spine/opf:itemref', ns):
                    ET.fromstring(package.read('EPUB/' + hrefs[ref.get('idref')]))
                if f'Revision: {revision}.' not in package.read('EPUB/package.opf').decode():
                    raise RuntimeError('Replacement EPUB provenance does not match the staged revision')
            archive = state / 'reconciliations' / str(id) / revision
            archive.mkdir(parents=True, exist_ok=True)
            inventory_path = archive / 'inventory.json'
            if not inventory_path.exists():
                current = next((entry for entry in json.loads((directory / 'bookmarks.json').read_text()) if entry['id'] == id), None)
                if not current or current['url'] != article['url'] or current['title'] != article['title']:
                    request['state'] = 'superseded'
                    save(path, request)
                    return
            notebook = Api(config['notebook_url'].rstrip('/') + '/api', config.get('notebook_token'))
            bookorbit = Api(config['bookorbit_url'], config['bookorbit_token'])
            shelf = Api(config['abs_url'], config['abs_token'])
            old_id = int(previous['book_id'])
            old_external = f'{previous["library_id"]}:{old_id}'
            scope = (config.get('source_name', 'bookorbit'), old_external)
            identity = f'Voxloom ebook {scope[0]}:{scope[1]}'
            old_path = f'/api/v1/books/{old_id}'
            with closing(sqlite3.connect(state / 'voxloom.db', timeout=60)) as db:
                if inventory_path.exists():
                    inventory = json.loads(inventory_path.read_text())
                else:
                    old = bookorbit.request(old_path)
                    if old and (old.get('libraryId', previous['library_id']) != previous['library_id'] or f'Voxloom Linkding bookmark {id}.' not in (old.get('description') or '') or not old.get('files') or any(f.get('format') != 'epub' for f in old['files'])):
                        raise RuntimeError('Existing BookOrbit edition contains unverified or manually added content')
                    book_ids = [row[0] for row in db.execute('SELECT id FROM books WHERE source=? AND external_id=?', scope)]
                    jobs = [row[0] for row in db.execute('SELECT jobs.id FROM jobs JOIN books ON jobs.book_id=books.id WHERE books.source=? AND books.external_id=?', scope)]
                    if old:
                        # Preserve the previous generated ebook before deleting a destination that may collide by title.
                        for file in old['files']:
                            backup = archive / f'old-{file["id"]}.epub'
                            if not backup.exists():
                                download = Request(bookorbit.base + f'/api/v1/books/files/{file["id"]}/download', headers={'Authorization': 'Bearer ' + bookorbit.token})
                                partial = backup.with_suffix('.partial')
                                with urlopen(download, timeout=900) as response, partial.open('wb') as destination:
                                    shutil.copyfileobj(response, destination)
                                partial.replace(backup)
                    managed = notebook_inventory(notebook, db, state, identity)
                    if len(managed['notebooks']) > 1:
                        raise RuntimeError('Multiple notebooks match the old content identity')
                    media = media_inventory(bookorbit, shelf, db, state, config['abs_libraries'], [], scope)
                    inventory = {'notebook': managed, 'media': media, 'jobs': jobs, 'books': book_ids}
                    with closing(sqlite3.connect(archive / 'catalogue.sqlite')) as destination:
                        db.backup(destination)
                    save(inventory_path, inventory)
                audit_published_audiobooks(bookorbit, shelf, db, work, archive, config['abs_libraries'], lambda message: print(message, flush=True), scope)
                # The maintenance gate has drained running jobs. Retire old
                # pending jobs even if an integration delete fails mid-retry.
                with db:
                    for book in inventory['books']:
                        db.execute("UPDATE jobs SET state='cancelled', cancel_requested=1, version=version+1 WHERE book_id=? AND state IN ('discovered','queued')", (book,))
                clean_notebook(notebook, state, inventory['notebook'], inventory['jobs'])
                clean_media(bookorbit, shelf, inventory['media'])
                if bookorbit.request(old_path) is not None:
                    bookorbit.request('/api/v1/books', 'DELETE', {'bookIds': [old_id]})
                    if bookorbit.request(old_path) is not None:
                        raise RuntimeError('Old generated EPUB was not removed')
                spec = importlib.util.spec_from_file_location('importer', os.environ['VOXLOOM_IMPORTER'])
                importer = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(importer)
                orbit = importer.BookOrbit(config['bookorbit_url'], config['bookorbit_token'], int(previous['library_id']))
                new_id = request.get('new_book_id') or orbit.recover(list(orbit.catalogue()), article, request['file'], allow_legacy=False)
                if new_id is None:
                    new_id = orbit.upload(epub)
                request['new_book_id'] = new_id
                save(path, request)
                detail = orbit.detail(new_id)
                if not importer.owns_book(detail, id) or f'Revision: {revision}.' not in (detail.get('description') or ''):
                    raise RuntimeError('Replacement EPUB has not yet been verified')
                for notebook_id in inventory['notebook']['notebooks']:
                    notebook.request('/notebooks/' + quote(notebook_id, safe=''), 'PUT', {'voxloom_identity': f'Voxloom ebook {scope[0]}:{previous["library_id"]}:{new_id}', 'name': article['title']})
                cache = state / 'notebook-links'
                for entry in cache.glob('*.json'):
                    link = json.loads(entry.read_text())
                    if link.get('notebook_id') in inventory['notebook']['notebooks']:
                        entry.replace(archive / entry.name)
                for job in inventory['jobs']:
                    if UUID.fullmatch(job):
                        remove(work / job)
                        remove(work / '.pipeline-traces' / job)
                        if config.get('scratch'):
                            remove(Path(config['scratch']) / f'proc-{job}')
                            session = uuid.uuid5(uuid.NAMESPACE_URL, f'voxloom-production-v3/{job}')
                            remove(Path(config['scratch']) / f'proc-{session}')
                            session = uuid.uuid5(uuid.NAMESPACE_URL, f'voxloom-source-recovery-v1/{job}')
                            remove(Path(config['scratch']) / f'proc-{session}')
                fingerprint = hashlib.sha256(identity.encode()).hexdigest()
                for folder in ('.notebook-import', '.notebook-research', '.web-research'):
                    remove(work / folder / fingerprint)
                with db:
                    for book in inventory['books']:
                        db.execute('DELETE FROM media WHERE book_id=?', (book,))
                        db.execute('DELETE FROM jobs WHERE book_id=?', (book,))
                        db.execute('DELETE FROM books WHERE id=?', (book,))
                manifest = state / 'bookorbit-editions.json'
                if manifest.exists():
                    links = json.loads(manifest.read_text())
                    links.pop(str(old_id), None)
                    save(manifest, links)
                imports[id] = {'id': id, 'book_id': new_id, 'library_id': previous['library_id'], 'title': article['title'], 'url': article['url'], 'revision': revision}
                save(imports_path, list(imports.values()))
                request['state'] = 'published'
                request.pop('reason', None)
                request.pop('next_retry', None)
                save(path, request)
        except Exception as error:
            request['state'] = 'failed'
            request['reason'] = str(error)[:240]
            request['attempts'] = int(request.get('attempts', 0)) + 1
            request['next_retry'] = time.time() + min(21600, 300 * 3 ** min(request['attempts'] - 1, 4))
            save(path, request)
            raise


def main(config):
    if 'replacement_id' in config:
        return reconcile_article(config)
    state, work = Path(config['state']), Path(config['work'])
    run = config['run_id']
    if not UUID.fullmatch(run):
        raise ValueError('Invalid reset identifier')
    archive = state / 'resets' / run
    archive.mkdir(parents=True, exist_ok=True)
    def progress(message):
        (archive / 'progress.txt').write_text(message)
        print(message, flush=True)
    notebook = Api(config['notebook_url'].rstrip('/') + '/api', config.get('notebook_token'))
    bookorbit = Api(config['bookorbit_url'], config['bookorbit_token'])
    shelf = Api(config['abs_url'], config['abs_token'])
    # The independently scheduled BookOrbit linker takes the same lock.
    with (state / 'bookorbit-editions.lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        with closing(sqlite3.connect(state / 'voxloom.db', timeout=60)) as db:
            backup = archive / 'catalogue.sqlite'
            if not backup.exists():
                with closing(sqlite3.connect(backup)) as destination:
                    db.backup(destination)
            inventory_path = archive / 'inventory.json'
            if inventory_path.exists():
                inventory = json.loads(inventory_path.read_text())
            else:
                progress('Identifying generated media and Notebook sources')
                inventory = {'notebook': notebook_inventory(notebook, db, state), 'media': media_inventory(bookorbit, shelf, db, state, config['abs_libraries'], config.get('output_dirs', []))}
                save(inventory_path, inventory)
            audit_published_audiobooks(bookorbit, shelf, db, work, archive, config['abs_libraries'], progress)
            managed = inventory['notebook']
            progress('Stopping generated Notebook commands and episodes')
            notebook.request('/voxloom/reset', 'POST', {'sources': managed['sources'], 'notes': managed['notes']}, {'X-Voxloom-Reset-Token': (state / 'reset-auth/key').read_text().strip()})
            for notebook_id, source_id in managed['detach']:
                notebook.request(f'/notebooks/{quote(notebook_id, safe="")}/sources/{quote(source_id, safe="")}', 'DELETE')
            for index, source_id in enumerate(managed['sources'], 1):
                progress(f'Removing Notebook source {index}/{len(managed["sources"])}')
                notebook.delete('/sources/' + quote(source_id, safe=''))
            for note in managed['notes']:
                notebook.delete('/notes/' + quote(note, safe=''))
            progress('Removing generated BookOrbit editions and Audiobookshelf items')
            for edition in inventory['media']['bookorbit']:
                endpoint = f'/api/v1/books/{edition}'
                if bookorbit.request(endpoint) is not None:
                    bookorbit.request(endpoint + '/link', 'DELETE')
                    bookorbit.request('/api/v1/books', 'DELETE', {'bookIds': [edition]})
                if bookorbit.request(endpoint) is not None:
                    raise RuntimeError('Generated BookOrbit edition was not removed')
            for item in inventory['media']['abs']:
                endpoint = f'/api/items/{item}'
                if shelf.request(endpoint) is not None:
                    shelf.request(endpoint + '?hard=1', 'DELETE')
                if shelf.request(endpoint) is not None:
                    raise RuntimeError('Generated Audiobookshelf item was not removed')
            cache = state / 'notebook-links'
            if cache.exists():
                cache.rename(archive / 'notebook-links')
            for path in work.iterdir():
                if UUID.fullmatch(path.name) or path.name in ('.notebook-import', '.notebook-research', '.web-research'):
                    remove(path)
            clear_pipeline_traces(work)
            if config.get('scratch'):
                for path in Path(config['scratch']).glob('proc-*'):
                    remove(path)
            with db:
                db.execute('DELETE FROM media')
                db.execute('DELETE FROM jobs')
                db.execute('DELETE FROM books')
            (state / 'bookorbit-editions.json').unlink(missing_ok=True)
            progress('Generated library cleared; rediscovering content')


if __name__ == '__main__':
    os.umask(0o077)
    main(json.load(sys.stdin))
