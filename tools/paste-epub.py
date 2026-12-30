"""Create a stable, escaped EPUB from an original pasted text submission."""
import html
import json
import sys
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED, ZIP_STORED


def write_epub(record, target):
    title = html.escape(record['title'])
    author = html.escape(record.get('author') or 'Voxloom')
    digest = record['id']
    body = ''.join(f'<p>{html.escape(line)}</p>' for line in record['text'].split('\n') if line.strip())
    path = Path(target)
    partial = path.with_suffix('.partial')
    with ZipFile(partial, 'w', compression=ZIP_DEFLATED) as archive:
        archive.writestr('mimetype', 'application/epub+zip', compress_type=ZIP_STORED)
        archive.writestr('META-INF/container.xml', '<?xml version="1.0"?><container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>')
        archive.writestr('book.opf', f'''<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">urn:voxloom:paste:{digest}</dc:identifier><dc:title>{title}</dc:title><dc:creator>{author}</dc:creator><dc:language>en</dc:language><dc:subject>Voxloom pasted text</dc:subject><dc:description>Voxloom pasted text {digest}.</dc:description><meta property="dcterms:modified">2026-01-01T00:00:00Z</meta></metadata><manifest><item id="body" href="content.xhtml" media-type="application/xhtml+xml"/><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/></manifest><spine><itemref idref="body"/></spine></package>''')
        archive.writestr('content.xhtml', f'<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>{title}</title></head><body>{body}</body></html>')
        archive.writestr('nav.xhtml', f'<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Contents</title></head><body><nav epub:type="toc"><ol><li><a href="content.xhtml">{title}</a></li></ol></nav></body></html>')
    partial.replace(path)


if __name__ == '__main__':
    write_epub(json.load(sys.stdin), sys.argv[1])
