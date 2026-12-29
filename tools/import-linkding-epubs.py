"""Build EPUBs from rendered Linkding pages and import them into BookOrbit."""
from datetime import datetime, timezone
import html
import json
import os
from pathlib import Path
import subprocess
from urllib.parse import urlsplit
from urllib.request import Request, urlopen
import zipfile


def write_epub(article, source, destination):
    """Package the sanitized rendered body with EPUB 3 navigation and provenance."""
    body = source.read_text(encoding="utf-8").split("<body>", 1)[1].split("</body>", 1)[0]
    title = html.escape(article["title"])
    url = html.escape(article["url"])
    author = html.escape(urlsplit(article["url"]).hostname or "Linkding")
    marker = f'Voxloom Linkding bookmark {article["id"]}'
    identifier = f'urn:voxloom:linkding:{article["id"]}'
    modified = datetime.fromtimestamp(source.stat().st_mtime, timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z")
    files = {
        "META-INF/container.xml": '<?xml version="1.0" encoding="UTF-8"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="EPUB/package.opf" media-type="application/oebps-package+xml"/></rootfiles></container>',
        "EPUB/package.opf": f'''<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="publication-id">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:identifier id="publication-id">{identifier}</dc:identifier><dc:title>{title}</dc:title>
<dc:creator>{author}</dc:creator><dc:language>und</dc:language><dc:source>{url}</dc:source>
<dc:subject>Linkding</dc:subject><dc:description>{marker}. Original URL: {url}</dc:description>
<meta property="dcterms:modified">{modified}</meta></metadata>
<manifest><item id="content" href="content.xhtml" media-type="application/xhtml+xml"/>
<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/></manifest>
<spine><itemref idref="content"/></spine></package>''',
        "EPUB/content.xhtml": f'<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>{title}</title></head><body>{body}</body></html>',
        "EPUB/nav.xhtml": f'<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Contents</title></head><body><nav epub:type="toc"><h1>Contents</h1><ol><li><a href="content.xhtml">{title}</a></li></ol></nav></body></html>',
    }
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

    def recover(self, catalogue, article, filename):
        marker = f'Voxloom Linkding bookmark {article["id"]}.'
        candidates = []
        for book in catalogue:
            if book.get("title") != article["title"] and not any(file.get("filename") == filename for file in book.get("files", [])):
                continue
            detail = self.request(f"/api/v1/books/{book['id']}")
            if marker in (detail.get("description") or "") or any(file.get("filename") == filename for file in detail.get("files", [])):
                candidates.append(int(book["id"]))
        if len(candidates) > 1:
            raise RuntimeError("Multiple BookOrbit EPUBs match the same Linkding bookmark")
        return candidates[0] if candidates else None


def main():
    directory = Path(os.environ["VOXLOOM_LINKDING_EXPORT"])
    manifest_path = directory / "manifest.json"
    if not manifest_path.exists():
        return
    articles = json.loads(manifest_path.read_text())
    imports_path = directory / "bookorbit-imports.json"
    imported = {entry["id"]: entry for entry in json.loads(imports_path.read_text())} if imports_path.exists() else {}
    pending = [entry for entry in articles if entry["id"] not in imported]
    if not pending:
        return
    token = (Path(os.environ["CREDENTIALS_DIRECTORY"]) / "bookorbit-key").read_text().strip()
    orbit = BookOrbit(os.environ["BOOKORBIT_URL"], token, int(os.environ["BOOKORBIT_LIBRARY_ID"]))
    catalogue = list(orbit.catalogue())
    epubs = directory / "epubs"
    epubs.mkdir(exist_ok=True)
    failed = 0
    for article in pending:
        identifier = int(article["id"])
        filename = f"Linkding-{identifier}.epub"
        if article["file"] != f"{identifier}.html":
            continue
        try:
            path = epubs / filename
            write_epub(article, directory / article["file"], path)
            book_id = orbit.recover(catalogue, article, filename)
            if book_id is None:
                book_id = orbit.upload(path)
            imported[identifier] = {"id": identifier, "book_id": book_id, "library_id": orbit.library,
                                    "title": article["title"], "url": article["url"]}
            atomic_json(imports_path, list(imported.values()))
            print(f"Linkding bookmark {identifier} imported into BookOrbit as {book_id}", flush=True)
        except (OSError, ValueError, KeyError, IndexError, RuntimeError) as error:
            failed += 1
            print(f"Linkding bookmark {identifier} import will retry: {error}", flush=True)
    if failed:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
