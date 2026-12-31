"""Reconcile published Audiobookshelf audiobooks into BookOrbit linked editions.

BookOrbit routes: server/src/modules/upload/upload.controller.ts and
server/src/modules/book-link/book-link.controller.ts. Audiobookshelf exposes
GET /api/items/{itemId}?expanded=1 and /api/items/{itemId}/file/{ino}/download.
"""

import argparse
import fcntl
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import urllib.request


AUDIO_FORMATS = {"m4b", "m4a", "mp3", "opus", "ogg", "flac", "wav"}


class Api:
    def __init__(self, base, token):
        self.base = base.rstrip("/")
        self.token = token

    def open(self, path, data=None, method=None):
        headers = {"Content-Type": "application/json"}
        if self.token:
            headers["Authorization"] = "Bearer " + self.token
        return urllib.request.urlopen(urllib.request.Request(
            self.base + path, data=json.dumps(data).encode() if data is not None else None,
            headers=headers, method=method,
        ), timeout=120)

    def json(self, path, data=None, method=None):
        with self.open(path, data, method) as response:
            return json.load(response)

    def upload(self, library, path):
        response = subprocess.run([
            os.environ.get("CURL", "curl"), "--fail-with-body", "--silent", "--show-error",
            "--max-time", "1800", "--header", "@-", "--form", f"file=@{path}",
            f"{self.base}/api/v1/libraries/{library}/upload",
        ], input="Authorization: Bearer " + self.token + "\n", text=True, capture_output=True)
        if response.returncode:
            raise RuntimeError("BookOrbit audiobook upload failed: " + response.stdout[:400])
        return json.loads(response.stdout)["bookId"]


def audio_files(book):
    return [f for f in book.get("files", []) if (f.get("format") or "").lower() in AUDIO_FORMATS]


def already_has_audio(book):
    return bool(audio_files(book)) or any(
        AUDIO_FORMATS.intersection(member.get("formats") or []) for member in book.get("linkedBooks", [])
    )


def normalized(text):
    return "".join(c for c in text.casefold() if c.isalnum())


def matching_item(items, title):
    # ABS normally names the containing folder from the upload title, even if an
    # embedded audio tag supplies a different title. Require a unique exact match.
    key = normalized(title)
    candidates = [item for item in items if key and key in {
        normalized(item.get("media", {}).get("metadata", {}).get("title") or ""),
        normalized(Path(item.get("relPath", "")).name),
    }]
    return candidates[0] if len(candidates) == 1 else None


def fingerprint(path):
    # BookOrbit's file-hash.utils.ts implements KOReader partial MD5, not full MD5.
    digest = hashlib.md5()
    with path.open("rb") as file:
        for offset in [0] + [1024 * 4**i for i in range(11)]:
            file.seek(offset)
            block = file.read(1024)
            if not block:
                break
            digest.update(block)
    return digest.hexdigest()


def library_books(books, library):
    page = 0
    while True:
        result = books.json(f"/api/v1/libraries/{library}/books", {"pagination": {"page": page, "size": 100}})
        yield from result["items"]
        if len(result["items"]) < 100:
            break
        page += 1


def abs_items(abs_api, library):
    page = 0
    while True:
        result = abs_api.json(f"/api/libraries/{library}/items?limit=100&page={page}")
        yield from result["results"]
        if len(result["results"]) < 100:
            break
        page += 1


def sync_one(books, abs_api, source, item, catalogue):
    book_id = source["id"]
    if already_has_audio(source):
        return {'already_linked': True, 'linked_books': [member.get('id') for member in source.get('linkedBooks', [])]}
    expanded = abs_api.json(f"/api/items/{item['id']}?expanded=1")
    files = expanded["media"].get("audioFiles", [])
    if not files:
        raise RuntimeError("Audiobookshelf item has no audio files")
    # Find an earlier successful upload even if the process died before linking it.
    existing = {}
    for card in catalogue:
        if audio_files(card):
            detail = books.json(f"/api/v1/books/{card['id']}")
            for f in audio_files(detail):
                if f.get("fileHash") and f.get("sizeBytes"):
                    existing[(f["fileHash"], f["sizeBytes"])] = card["id"]
    editions = []
    with tempfile.TemporaryDirectory(prefix="voxloom-bookorbit-") as directory:
        for index, audio in enumerate(files, 1):
            ext = audio["metadata"]["ext"].lower().lstrip(".")
            if ext not in AUDIO_FORMATS:
                raise RuntimeError("Unsupported audiobook file format")
            title = re.sub(r"[^\w .-]", "-", source["title"])[:100].strip() or "Audiobook"
            path = Path(directory) / f"{title} - Voxloom {book_id}-{index}.{ext}"
            with abs_api.open(f"/api/items/{item['id']}/file/{audio['ino']}/download") as response, path.open("wb") as output:
                shutil.copyfileobj(response, output, 1024 * 1024)
            if path.stat().st_size != audio["metadata"]["size"]:
                raise RuntimeError("Incomplete audiobook download")
            identity = (fingerprint(path), path.stat().st_size)
            edition = existing.get(identity)
            if edition is None:
                edition = books.upload(source["libraryId"], path)
                existing[identity] = edition
                catalogue.append({"id": edition, "files": [{"format": ext}]})
            editions.append(edition)
            if os.environ.get('VOXLOOM_STATE_DIR'):
                manifest = Path(os.environ['VOXLOOM_STATE_DIR']) / 'bookorbit-editions.json'
                records = json.loads(manifest.read_text()) if manifest.exists() else {}
                records[str(book_id)] = sorted(set(records.get(str(book_id), []) + [edition]))
                partial = manifest.with_suffix('.partial')
                partial.write_text(json.dumps(records))
                partial.replace(manifest)
            path.unlink()
    ids = list(dict.fromkeys([book_id, *editions]))
    if len(ids) > 1:
        books.json("/api/v1/books/links", {"bookIds": ids})
    for edition in editions:
        detail = books.json(f"/api/v1/books/{edition}")
        if not detail.get("title") or detail["title"].casefold() == "input":
            books.json(f"/api/v1/books/{edition}/metadata", {"title": source["title"]}, method="PATCH")
    verified = books.json(f"/api/v1/books/{book_id}")
    if not already_has_audio(verified):
        raise RuntimeError("BookOrbit did not expose the audiobook link after publishing")
    print(f"Linked BookOrbit book {book_id} to audiobook editions {editions}", flush=True)
    return {'editions': editions}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--recover-library", type=int, help="Reconcile existing ABS items by unique source title while Voxloom is offline")
    args = parser.parse_args()
    credentials = Path(os.environ["CREDENTIALS_DIRECTORY"])
    token_path = credentials / "api-token"
    voxloom = Api(os.environ["VOXLOOM_URL"], token_path.read_text().strip() if token_path.exists() else None)
    books = Api(os.environ["BOOKORBIT_URL"], (credentials / "bookorbit-key").read_text().strip())
    abs_api = Api(os.environ["ABS_URL"], (credentials / "abs-token").read_text().strip())
    items = list(abs_items(abs_api, os.environ["ABS_LIBRARY_ID"]))
    if args.recover_library:
        catalogue = list(library_books(books, args.recover_library))
        ebooks = [card for card in catalogue if not audio_files(card)]
        candidates = [(card["id"], args.recover_library, matching_item(items, card.get("title") or ""), None)
                      for card in ebooks if sum(normalized(other.get("title") or "") == normalized(card.get("title") or "") for other in ebooks) == 1]
    else:
        candidates = []
        for media in voxloom.json("/api/v1/media"):
            if media["kind"] != "audiobook" or media["target"] != "audiobookshelf":
                continue
            source = voxloom.json(f"/api/v1/books/{media['book_id']}")
            if source["source"] != "bookorbit":
                continue
            library, book_id = map(int, source["external_id"].split(":"))
            target_id = media.get("target_item_id")
            item = next((candidate for candidate in items if candidate['id'] == target_id), None) if target_id else matching_item(items, source["title"])
            if target_id and item is None:
                print(f"Published ABS item for BookOrbit book {book_id} is not yet present; retrying", flush=True)
                continue
            candidates.append((book_id, library, item, media.get('job_id')))
    catalogues = {}
    failed = False
    trace_module = None
    if os.environ.get('VOXLOOM_TRACE_HELPER'):
        try:
            spec = importlib.util.spec_from_file_location('pipeline_trace', os.environ['VOXLOOM_TRACE_HELPER'])
            trace_module = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(trace_module)
        except (OSError, ImportError, AttributeError) as error:
            print(f'Pipeline trace unavailable: {error}', flush=True)
            trace_module = None
    for book_id, library, item, job in candidates:
        if item is None:
            continue
        trace = None
        try:
            if library not in catalogues:
                catalogues[library] = list(library_books(books, library))
            source = books.json(f"/api/v1/books/{book_id}")
            if trace_module and job:
                trace_dir = Path(os.environ['VOXLOOM_TRACE_DIR']) / job
                trace_marker = trace_dir / '.bookorbit-link-completed'
                recorded = already_has_audio(source) and trace_marker.is_file()
                if not recorded:
                    trace = trace_module.TraceStep(job, 'BookOrbit audiobook connection', 'BookOrbit', input={'book_id':book_id,'audiobookshelf_item':item['id']})
            result = sync_one(books, abs_api, source, item, catalogues[library])
            if trace:
                trace.finish(result)
                if trace.path:
                    try:
                        trace_marker.touch()
                    except OSError:
                        pass
        except (OSError, RuntimeError, ValueError) as error:
            if trace:
                trace.fail(error)
            print(f"Unable to link BookOrbit book {book_id}: {error}", flush=True)
            failed = True
    if failed:
        raise SystemExit(1)


if __name__ == "__main__":
    if os.environ.get('VOXLOOM_STATE_DIR'):
        state = Path(os.environ['VOXLOOM_STATE_DIR'])
        with (state / 'bookorbit-editions.lock').open('a') as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            reset = state / 'reset-status.json'
            if not reset.exists() or json.loads(reset.read_text()).get('state') not in ('running', 'failed'):
                main()
    else:
        main()
