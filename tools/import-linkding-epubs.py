"""Build EPUBs from rendered Linkding pages and import them into BookOrbit."""
from datetime import datetime, timezone
import html
import hashlib
import fcntl
import json
import os
from pathlib import Path
import subprocess
import time
from urllib.parse import urlsplit
from urllib.request import Request, urlopen
from urllib.error import HTTPError
import zipfile
import xml.etree.ElementTree as ET


def write_epub(article, source, destination):
    """Package the sanitized rendered body with EPUB 3 navigation and provenance."""
    body = source.read_text(encoding="utf-8").split("<body>", 1)[1].split("</body>", 1)[0]
    title = html.escape(article["title"])
    url = html.escape(article["url"])
    author = html.escape(urlsplit(article["url"]).hostname or "Linkding")
    marker = f'Voxloom Linkding bookmark {article["id"]}'
    revision = article.get('revision')
    provenance = f'{marker}. Original URL: {url}' + (f'. Revision: {revision}.' if revision else '')
    identifier = f'urn:voxloom:linkding:{article["id"]}'
    modified = datetime.fromtimestamp(source.stat().st_mtime, timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z")
    files = {
        "META-INF/container.xml": '<?xml version="1.0" encoding="UTF-8"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="EPUB/package.opf" media-type="application/oebps-package+xml"/></rootfiles></container>',
        "EPUB/package.opf": f'''<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="publication-id">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:identifier id="publication-id">{identifier}</dc:identifier><dc:title>{title}</dc:title>
<dc:creator>{author}</dc:creator><dc:language>und</dc:language><dc:source>{url}</dc:source>
<dc:subject>Linkding</dc:subject><dc:description>{provenance}</dc:description>
<meta property="dcterms:modified">{modified}</meta></metadata>
<manifest><item id="content" href="content.xhtml" media-type="application/xhtml+xml"/>
<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/></manifest>
<spine><itemref idref="content"/></spine></package>''',
        "EPUB/content.xhtml": f'<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>{title}</title></head><body>{body}</body></html>',
        "EPUB/nav.xhtml": f'<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Contents</title></head><body><nav epub:type="toc"><h1>Contents</h1><ol><li><a href="content.xhtml">{title}</a></li></ol></nav></body></html>',
    }
    sections = ET.fromstring(f'<body>{body}</body>').findall('section')
    if sections and all(section.get('data-voxloom-chapter') for section in sections):
        items, spine, navigation = [], [], []
        del files['EPUB/content.xhtml']
        for index, section in enumerate(sections, 1):
            chapter = html.escape(section.get('data-voxloom-chapter'))
            chapter_url = html.escape(section.get('data-source', ''))
            filename = f'chapter-{index}.xhtml'
            contents = ''.join(ET.tostring(child, encoding='unicode') for child in section)
            files[f'EPUB/{filename}'] = f'<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>{chapter}</title><meta name="source" content="{chapter_url}"/></head><body>{contents}</body></html>'
            items.append(f'<item id="chapter-{index}" href="{filename}" media-type="application/xhtml+xml"/>')
            spine.append(f'<itemref idref="chapter-{index}"/>')
            navigation.append(f'<li><a href="{filename}">{chapter}</a></li>')
        files['EPUB/package.opf'] = files['EPUB/package.opf'].replace('<item id="content" href="content.xhtml" media-type="application/xhtml+xml"/>', ''.join(items)).replace('<itemref idref="content"/>', ''.join(spine))
        files['EPUB/nav.xhtml'] = files['EPUB/nav.xhtml'].replace(f'<li><a href="content.xhtml">{title}</a></li>', ''.join(navigation))
    temporary = destination.with_suffix(".epub.partial")
    with zipfile.ZipFile(temporary, "w") as archive:
        archive.writestr(zipfile.ZipInfo("mimetype"), "application/epub+zip", compress_type=zipfile.ZIP_STORED)
        for name, value in files.items():
            archive.writestr(zipfile.ZipInfo(name), value, compress_type=zipfile.ZIP_DEFLATED)
    temporary.replace(destination)


def atomic_json(path, data):
    temporary = path.with_suffix(path.suffix + ".partial")
    temporary.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
    temporary.replace(path)


class BookOrbit:
    def __init__(self, base, token, library):
        self.base = base.rstrip("/")
        self.token = token
        self.library = library

    def request(self, path, body=None):
        request = Request(self.base + path, data=json.dumps(body).encode() if body is not None else None,
                          headers={"Authorization": "Bearer " + self.token, "Content-Type": "application/json"})
        with urlopen(request, timeout=120) as response:
            return json.load(response)

    def detail(self, book_id):
        try:
            return self.request(f'/api/v1/books/{book_id}')
        except HTTPError as error:
            if error.code == 404:
                return None
            raise

    def catalogue(self):
        page = 0
        while True:
            result = self.request(f"/api/v1/libraries/{self.library}/books", {"pagination": {"page": page, "size": 100}})
            yield from result["items"]
            if len(result["items"]) < 100:
                break
            page += 1

    def upload(self, path):
        response = subprocess.run([
            os.environ["CURL"], "--fail-with-body", "--silent", "--show-error", "--max-time", "1800",
            "--header", "@-", "--form", f"file=@{path}", f"{self.base}/api/v1/libraries/{self.library}/upload",
        ], input="Authorization: Bearer " + self.token + "\n", text=True, capture_output=True)
        if response.returncode:
            raise RuntimeError("BookOrbit EPUB upload failed: " + response.stdout[:300])
        return int(json.loads(response.stdout)["bookId"])

    def recover(self, catalogue, article, filename, allow_legacy=True):
        marker = f'Voxloom Linkding bookmark {article["id"]}.'
        candidates = []
        conflicts = []
        for book in catalogue:
            if not any(file.get('format') == 'epub' for file in book.get('files', [])):
                continue
            detail = self.request(f"/api/v1/books/{book['id']}")
            description = detail.get('description') or ''
            revision = article.get('revision')
            if marker in description:
                if not revision or f'Revision: {revision}.' in description or (allow_legacy and 'Revision:' not in description and description.rstrip().endswith(f'Original URL: {article["url"]}')):
                    candidates.append(int(book["id"]))
                else:
                    conflicts.append(int(book['id']))
            elif any(file.get('format') == 'epub' and file.get('filename') == filename for file in detail.get('files', [])):
                # Metadata can arrive after BookOrbit accepts the upload.
                # Recover the exact filename, then verify provenance separately.
                candidates.append(int(book['id']))
        if len(candidates) > 1 or conflicts:
            raise RuntimeError("Multiple BookOrbit EPUBs match the same Linkding bookmark")
        return candidates[0] if candidates else None


def revision_for(article, source):
    digest = hashlib.sha256()
    digest.update(json.dumps([article['url'], article['title']], ensure_ascii=False).encode())
    digest.update(source.read_bytes())
    return digest.hexdigest()


def owns_book(detail, bookmark):
    return bool(detail and f'Voxloom Linkding bookmark {bookmark}.' in (detail.get('description') or '') and any(f.get('format') == 'epub' for f in detail.get('files', [])))


def epub_body(path):
    with zipfile.ZipFile(path) as package:
        opf = ET.fromstring(package.read('EPUB/package.opf'))
        ns = {'opf': 'http://www.idpf.org/2007/opf'}
        hrefs = {item.get('id'): item.get('href') for item in opf.findall('opf:manifest/opf:item', ns)}
        texts = []
        for ref in opf.findall('opf:spine/opf:itemref', ns):
            tree = ET.fromstring(package.read('EPUB/' + hrefs[ref.get('idref')]))
            body = tree.find('{http://www.w3.org/1999/xhtml}body')
            texts.extend(body.itertext())
        return ' '.join(' '.join(texts).split())


def main():
    directory = Path(os.environ["VOXLOOM_LINKDING_EXPORT"])
    with (directory / 'import.lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        try:
            reconcile(directory)
            atomic_json(directory / 'import-health.json', {'state':'ok','at':time.time()})
        except Exception as error:
            atomic_json(directory / 'import-health.json', {'state':'failed','at':time.time(),'reason':str(error)[:240]})
            raise


def reconcile(directory):
    manifest_path = directory / "manifest.json"
    if not manifest_path.exists():
        return
    articles = json.loads(manifest_path.read_text())
    imports_path = directory / "bookorbit-imports.json"
    imported = {entry["id"]: entry for entry in json.loads(imports_path.read_text())} if imports_path.exists() else {}
    bookmarks_path = directory / 'bookmarks.json'
    bookmarks = {entry['id']: entry for entry in json.loads(bookmarks_path.read_text())} if bookmarks_path.exists() else {entry['id']: entry for entry in articles}
    status_path = directory / 'import-status.json'
    statuses = json.loads(status_path.read_text()) if status_path.exists() else {}
    replacements = directory / 'replacements'
    replacements.mkdir(exist_ok=True)
    token = (Path(os.environ["CREDENTIALS_DIRECTORY"]) / "bookorbit-key").read_text().strip()
    orbit = BookOrbit(os.environ["BOOKORBIT_URL"], token, int(os.environ["BOOKORBIT_LIBRARY_ID"]))
    catalogue = list(orbit.catalogue())
    # Discover target deletions using the authoritative catalogue every pass.
    catalogue_ids = {int(book['id']) for book in catalogue}
    epubs = directory / "epubs"
    epubs.mkdir(exist_ok=True)
    failed = 0
    for identifier, previous in imported.items():
        if identifier not in bookmarks:
            statuses[str(identifier)] = {'state': 'removed', 'book_id': previous['book_id'], 'updated_at': time.time()}
    for article in articles:
        identifier = int(article["id"])
        key = str(identifier)
        request_path = directory / 'import-requests' / f'{identifier}.json'
        request = json.loads(request_path.read_text()) if request_path.exists() else {}
        if identifier not in bookmarks:
            continue
        if article["file"] != f"{identifier}.html":
            continue
        previous = imported.get(identifier)
        if article['url'] != bookmarks[identifier]['url'] or article['title'] != bookmarks[identifier]['title']:
            statuses[key] = {'state': 'awaiting_render', 'book_id': previous['book_id'] if previous else None, 'updated_at': time.time()}
            continue
        prior_status = statuses.get(key, {})
        if prior_status.get('state') == 'failed' and prior_status.get('url') == article['url'] and prior_status.get('request_nonce') == request.get('nonce') and time.time() < prior_status.get('next_retry', 0):
            continue
        try:
            revision = revision_for(article, directory / article['file'])
            article = {**article, 'revision': revision}
            filename = f'Linkding-{identifier}-{revision[:16]}.epub'
            path = epubs / filename
            existing = orbit.detail(previous['book_id']) if previous and previous['book_id'] in catalogue_ids else None
            if existing and not owns_book(existing, identifier):
                raise RuntimeError('Recorded BookOrbit item no longer has verified Linkding provenance')
            if existing and previous.get('revision') is None and previous['url'] == article['url'] and previous['title'] == article['title'] and not article.get('request_nonce'):
                legacy = epubs / f'Linkding-{identifier}.epub'
                write_epub(article, directory / article['file'], path)
                if not legacy.exists():
                    source_file = next(f for f in existing['files'] if f.get('format') == 'epub')
                    download = Request(orbit.base + f'/api/v1/books/files/{source_file["id"]}/download', headers={'Authorization': 'Bearer ' + orbit.token})
                    partial = legacy.with_suffix('.partial')
                    with urlopen(download, timeout=900) as response, partial.open('wb') as destination:
                        import shutil
                        shutil.copyfileobj(response, destination)
                    partial.replace(legacy)
                if epub_body(legacy) == epub_body(path):
                    previous['revision'] = revision
                    atomic_json(imports_path, list(imported.values()))
            if existing and previous.get('revision') == revision:
                statuses[key] = {'state': 'imported', 'book_id': previous['book_id'], 'revision': revision, 'updated_at': time.time(), 'request_nonce': request.get('nonce')}
                continue
            # Keep the last successful mapping until maintenance publishes and
            # verifies the replacement. The server owns job and Notebook cleanup.
            write_epub(article, directory / article["file"], path)
            if previous:
                replacement_path = replacements / f'{identifier}.json'
                replacement = json.loads(replacement_path.read_text()) if replacement_path.exists() else {}
                if replacement.get('state') in ('queued', 'running', 'published'):
                    statuses[key] = {'state': 'replacing', 'book_id': previous['book_id'], 'revision': revision, 'updated_at': time.time()}
                    continue
                if replacement.get('state') == 'failed':
                    if request.get('nonce') != replacement.get('request_nonce') or time.time() >= replacement.get('next_retry', 0):
                        replacement['state'] = 'queued'
                        replacement['request_nonce'] = request.get('nonce')
                        atomic_json(replacement_path, replacement)
                else:
                    atomic_json(replacement_path, {'id': identifier, 'state': 'queued', 'revision': revision, 'previous': previous, 'article': article, 'file': filename, 'request_nonce': request.get('nonce')})
                statuses[key] = {'state': 'replacing', 'book_id': previous['book_id'], 'revision': revision, 'updated_at': time.time()}
                continue
            pending = prior_status.get('pending_book_id') if prior_status.get('revision') == revision else None
            book_id = pending or orbit.recover(catalogue, article, filename)
            if book_id is None:
                book_id = orbit.upload(path)
            since = prior_status.get('pending_since', time.time()) if pending else time.time()
            pending_status = {'state':'verifying', 'pending_book_id':book_id, 'pending_since':since,
                              'revision':revision, 'updated_at':time.time(), 'url':article['url'],
                              'request_nonce':request.get('nonce')}
            statuses[key] = pending_status
            atomic_json(status_path, statuses)
            detail = orbit.detail(book_id)
            if not owns_book(detail, identifier):
                if time.time() - since < 900:
                    print(f'Linkding bookmark {identifier} is waiting for BookOrbit metadata', flush=True)
                    continue
                raise RuntimeError('BookOrbit did not verify EPUB provenance within 15 minutes')
            imported[identifier] = {"id": identifier, "book_id": book_id, "library_id": orbit.library,
                                    "title": article["title"], "url": article["url"], 'revision': revision}
            atomic_json(imports_path, list(imported.values()))
            statuses[key] = {'state': 'imported', 'book_id': book_id, 'revision': revision, 'updated_at': time.time(), 'request_nonce': request.get('nonce')}
            print(f"Linkding bookmark {identifier} imported into BookOrbit as {book_id}", flush=True)
        except (OSError, ValueError, KeyError, IndexError, RuntimeError) as error:
            failed += 1
            attempts = int(prior_status.get('attempts', 0)) + 1
            pending_fields = {field: statuses[key][field] for field in ('pending_book_id', 'pending_since', 'revision') if key in statuses and field in statuses[key]}
            statuses[key] = {**pending_fields, 'state': 'failed', 'reason': str(error)[:240], 'book_id': previous['book_id'] if previous else None, 'updated_at': time.time(), 'url': article['url'], 'attempts': attempts, 'request_nonce':request.get('nonce'), 'next_retry':time.time()+min(21600,300*3**min(attempts-1,4))}
            print(f"Linkding bookmark {identifier} import will retry: {error}", flush=True)
        finally:
            atomic_json(status_path, statuses)
    atomic_json(status_path, statuses)
    if failed:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
