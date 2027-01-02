#!/usr/bin/env python3
"""Extract reading-order chapters from the EPUB package and navigation documents."""

import argparse
import hashlib
import html
import json
import posixpath
import re
from pathlib import Path
from urllib.parse import unquote, urlsplit
from xml.etree import ElementTree as ET
from zipfile import ZIP_STORED, ZIP_DEFLATED, ZipFile


MAX_UNCOMPRESSED = 256 * 1024 * 1024
BLOCKS = {'p', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'li', 'pre', 'blockquote', 'figcaption', 'td', 'dt', 'dd'}
SKIP = {'script', 'style', 'nav', 'head'}
EXCLUDED = {'toc', 'cover', 'titlepage', 'index', 'page-list', 'landmarks', 'copyright-page', 'halftitlepage'}


def tag(element):
    return element.tag.rsplit('}', 1)[-1]


def types(element):
    return set(element.attrib.get('{http://www.idpf.org/2007/ops}type', '').split())


def location(base, href):
    url = urlsplit(href)
    if url.scheme or url.netloc:
        return None
    path = posixpath.normpath(posixpath.join(posixpath.dirname(base), unquote(url.path))) if url.path else base
    if path.startswith('../') or path.startswith('/') or path == '..':
        return None
    return path, unquote(url.fragment)


def normalize(text):
    return ' '.join(text.split())


def normalize_heading(text):
    # Some book covers and headings use a separate span for every letter.
    # Join typographic letter spacing only in headings, preserving body text.
    text = re.sub(r'\[break\]', ' ', text, flags=re.I)
    text = re.sub(r'(?<![A-Za-z])(?:[A-Z]\s+){2,}[A-Z](?![A-Za-z])',
                  lambda match: re.sub(r'\s+', '', match.group()), text)
    return normalize(text)


def document_blocks(root):
    blocks, anchors = [], {}
    body = next((e for e in root.iter() if tag(e) == 'body'), root)
    if types(body) & EXCLUDED:
        return blocks, anchors

    def walk(element):
        if tag(element) in SKIP or types(element) & EXCLUDED:
            return
        if element.attrib.get('id'):
            anchors[element.attrib['id']] = len(blocks)
        if tag(element) in BLOCKS and not any(tag(child) in BLOCKS for child in element):
            # Record anchors within an inline element or heading, too.
            for child in element.iter():
                if child.attrib.get('id'):
                    anchors[child.attrib['id']] = len(blocks)
            text = normalize(''.join(element.itertext())) if tag(element) != 'pre' else ''.join(element.itertext()).strip()
            if text:
                if tag(element) in {'h1', 'h2', 'h3', 'h4', 'h5', 'h6'}:
                    text = normalize_heading(text)
                blocks.append((tag(element), text))
            return
        if element.text and element.text.strip():
            blocks.append(('p', normalize(element.text)))
        for child in element:
            walk(child)
            if child.tail and child.tail.strip():
                blocks.append(('p', normalize(child.tail)))

    walk(body)
    return blocks, anchors


def toc_entries(root, base):
    """Keep top-level chapters; descend through part/volume containers."""
    nav = next((e for e in root.iter() if tag(e) == 'nav' and 'toc' in types(e)), None)
    if nav is not None:
        def html_list(parent):
            for li in parent:
                if tag(li) != 'li':
                    continue
                anchor = next((e for e in li if tag(e) in ('a', 'span')), None)
                sub = next((e for e in li if tag(e) == 'ol'), None)
                label = normalize(''.join(anchor.itertext())) if anchor is not None else ''
                href = anchor.attrib.get('href') if anchor is not None else None
                if sub is not None and (not href or re.match(r'^(part|volume|book)\b', label, re.I)):
                    yield from html_list(sub)
                elif href and label:
                    yield location(base, href), label
        top = next((e for e in nav if tag(e) == 'ol'), None)
        return list(html_list(top)) if top is not None else []
    # EPUB 2 NCX navigation.
    nav = next((e for e in root.iter() if tag(e) == 'navMap'), None)
    if nav is None:
        return []

    def points(parent):
        for point in parent:
            if tag(point) != 'navPoint':
                continue
            label_el = next((e for e in point if tag(e) == 'navLabel'), None)
            label = normalize(''.join(label_el.itertext())) if label_el is not None else ''
            content = next((e for e in point if tag(e) == 'content'), None)
            href = content.attrib.get('src') if content is not None else None
            nested = any(tag(e) == 'navPoint' for e in point)
            if nested and (not href or re.match(r'^(part|volume|book)\b', label, re.I)):
                yield from points(point)
            elif href and label:
                yield location(base, href), label
    return list(points(nav))


def extract(epub):
    with ZipFile(epub) as archive:
        if sum(entry.file_size for entry in archive.infolist()) > MAX_UNCOMPRESSED:
            raise ValueError('EPUB exceeds expanded size limit')
        def xml(path):
            return ET.fromstring(archive.read(path))
        container = xml('META-INF/container.xml')
        opf_path = next(e.attrib['full-path'] for e in container.iter() if tag(e) == 'rootfile')
        opf = xml(opf_path)
        metadata = {name: next((normalize(''.join(e.itertext())) for e in opf.iter() if tag(e) == name), '') for name in ('title', 'creator', 'language', 'identifier')}
        manifest = {e.attrib['id']: (location(opf_path, e.attrib['href']), e) for e in opf.iter() if tag(e) == 'item'}
        spine = next(e for e in opf.iter() if tag(e) == 'spine')
        nav = next((loc[0] for loc, e in manifest.values() if loc and 'nav' in e.attrib.get('properties', '').split()), None)
        if nav is None and spine.attrib.get('toc') in manifest:
            nav = manifest[spine.attrib['toc']][0][0]
        entries = toc_entries(xml(nav), nav) if nav else []
        # Landmarks identify navigation/cover pages even when included in the spine.
        excluded_paths = set()
        if nav:
            for el in xml(nav).iter():
                if tag(el) == 'a' and types(el) & EXCLUDED and el.attrib.get('href'):
                    loc = location(nav, el.attrib['href'])
                    if loc and not loc[1]:
                        excluded_paths.add(loc[0])
        all_blocks, positions, boundaries = [], {}, {}
        for ref in spine:
            if tag(ref) != 'itemref' or ref.attrib.get('linear') == 'no':
                continue
            item = manifest.get(ref.attrib.get('idref'))
            if not item or item[0] is None:
                continue
            path = item[0][0]
            if path in excluded_paths or path == nav:
                continue
            root = xml(path)
            blocks, anchors = document_blocks(root)
            if not blocks:
                continue
            first = blocks[0][1]
            if re.fullmatch(r'(table of contents|contents|index|copyright|cover)', first, re.I):
                continue
            offset = len(all_blocks)
            positions[(path, '')] = offset
            positions.update({(path, anchor): offset + index for anchor, index in anchors.items()})
            all_blocks.extend(blocks)
            if not entries:
                for index, (kind, value) in enumerate(blocks):
                    if kind == 'h1' or (kind.startswith('h') and re.match(r'^chapter\b', value, re.I)):
                        boundaries[offset + index] = (value, path)
        for loc, label in entries:
            if loc in positions and not re.fullmatch(r'(table of contents|contents|index|cover|title page|copyright)', label, re.I):
                boundaries.setdefault(positions[loc], (label, '#'.join(part for part in loc if part)))
        if not all_blocks:
            raise ValueError('No substantive EPUB text found')
        boundaries.setdefault(0, ('Opening section', 'start'))
        ordered = sorted(boundaries)
        result = []
        for i, start in enumerate(ordered):
            end = ordered[i + 1] if i + 1 < len(ordered) else len(all_blocks)
            title, anchor = boundaries[start]
            title = normalize_heading(title)
            text = '\n\n'.join(value for _, value in all_blocks[start:end]).strip()
            if text:
                result.append((title, anchor, text))
        return result, metadata


def narration_epub(path, chapters, metadata):
    """Materialize the same chapter boundaries for the existing ebook2audiobook converter."""
    title = html.escape(metadata['title'] or 'Book')
    author = html.escape(metadata['creator'])
    language = html.escape(metadata['language'] or 'en')
    identifier = html.escape(metadata['identifier'] or 'voxloom-narration')
    with ZipFile(path, 'w', compression=ZIP_DEFLATED) as archive:
        archive.writestr('mimetype', 'application/epub+zip', compress_type=ZIP_STORED)
        archive.writestr('META-INF/container.xml', '<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>')
        items, refs, navigation = [], [], []
        for i, (chapter_title, _, text) in enumerate(chapters, 1):
            chapter = f'chapter-{i:03}'
            label = html.escape(chapter_title)
            items.append(f'<item id="{chapter}" href="{chapter}.xhtml" media-type="application/xhtml+xml"/>')
            refs.append(f'<itemref idref="{chapter}"/>')
            navigation.append(f'<li><a href="{chapter}.xhtml">{label}</a></li>')
            paragraphs = ''.join(f'<p>{html.escape(p)}</p>' for p in text.split('\n\n') if p.strip())
            archive.writestr(f'{chapter}.xhtml', f'<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml" xml:lang="{language}"><head><title>{label}</title></head><body>{paragraphs}</body></html>')
        archive.writestr('nav.xhtml', f'<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Contents</title></head><body><nav epub:type="toc"><ol>{"".join(navigation)}</ol></nav></body></html>')
        archive.writestr('book.opf', f'<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book-id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="book-id">{identifier}</dc:identifier><dc:title>{title}</dc:title><dc:creator>{author}</dc:creator><dc:language>{language}</dc:language><meta property="dcterms:modified">2026-01-01T00:00:00Z</meta></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>{"".join(items)}</manifest><spine>{"".join(refs)}</spine></package>')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('epub', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('max_chars', type=int)
    args = parser.parse_args()
    chapters, metadata = extract(args.epub)
    if sum(len(text) for _, _, text in chapters) > args.max_chars:
        raise ValueError('Complete ebook exceeds configured extraction limit')
    target = args.output / 'chapters'
    target.mkdir(parents=True, exist_ok=True)
    for old in target.glob('*.txt'):
        old.unlink()
    manifest = []
    for index, (title, anchor, text) in enumerate(chapters, 1):
        chapter_id = f'{index:03}'
        (target / f'{chapter_id}.txt').write_text(text, encoding='utf-8')
        manifest.append({'id': chapter_id, 'title': title, 'anchor': anchor, 'file': f'chapters/{chapter_id}.txt', 'sha256': hashlib.sha256(text.encode()).hexdigest(), 'words': len(text.split()), 'characters': len(text)})
    (args.output / 'book.txt').write_text('\n\n'.join(text for _, _, text in chapters), encoding='utf-8')
    narration_epub(args.output / 'narration.epub', chapters, metadata)
    roundtrip, _ = extract(args.output / 'narration.epub')
    if [normalize(text) for _, _, text in roundtrip] != [normalize(text) for _, _, text in chapters]:
        raise ValueError('Canonical narration EPUB changed the extracted chapter content')
    with args.epub.open('rb') as source:
        revision = hashlib.file_digest(source, 'sha256').hexdigest()
    (args.output / 'manifest.json').write_text(json.dumps({'version': 2, 'source_sha256': revision,
        'chapters': manifest, 'words': sum(chapter['words'] for chapter in manifest)}, ensure_ascii=False), encoding='utf-8')


if __name__ == '__main__':
    main()
