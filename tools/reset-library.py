"""Reset a quiesced Voxloom catalogue and its owned integration artifacts."""
import fcntl
import importlib.util
import json
import os
import re
import shutil
import sqlite3
import sys
import tempfile
import time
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


def remove(path):
    if path.is_symlink():
        path.unlink()
    elif path.is_dir():
        shutil.rmtree(path)


def notebook_inventory(notebook, db, state):
    known = {f'Voxloom ebook {source}:{external}': title for source, external, title in db.execute('SELECT source,external_id,title FROM books')}
    links = {}
    for cache in (state / 'notebook-links').glob('*.json'):
        link = json.loads(cache.read_text())
        links[link['notebook_id']] = link
    notebooks = notebook.request('/notebooks')
    managed = [(n, n.get('voxloom_identity') or (n.get('description') or '').split('\n')[0]) for n in notebooks]
    managed = [(n, identity) for n, identity in managed if identity.startswith('Voxloom ebook ')]
    managed_ids = {n['id'] for n, _ in managed}
    inventory = {'sources': [], 'detach': [], 'notes': []}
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


def media_inventory(bookorbit, shelf, db, state, libraries, output_dirs):
    # Record only matching generated ABS items and BookOrbit editions registered
    # by the publisher. Existing manually linked audio is preserved.
    spec = importlib.util.spec_from_file_location('linker', os.environ.get('VOXLOOM_LINKER', str(Path(__file__).with_name('bookorbit-link-audiobooks.py'))))
    linker = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(linker)
    items = set()
    editions = set()
    linked = json.loads((state / 'bookorbit-editions.json').read_text()) if (state / 'bookorbit-editions.json').exists() else {}
    for body, external in db.execute('SELECT media.body,books.external_id FROM media JOIN books ON media.book_id=books.id'):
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
        for edition in owned:
            if edition == int(original):
                continue
            detail = bookorbit.request(f'/api/v1/books/{edition}') or {}
            files = detail.get('files', [])
            if files and all(f.get('format') in AUDIO for f in files):
                editions.add(edition)
    return {'abs': sorted(items), 'bookorbit': sorted(editions)}


def main(config):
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
