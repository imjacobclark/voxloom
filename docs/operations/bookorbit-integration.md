# BookOrbit integration

Voxloom detects new ebooks by polling BookOrbit's documented HTTP API (see [ADR-0003](../adr/0003-bookorbit-integration.md)).

1. In BookOrbit create an API key: **Access: Read**, restricted to the libraries Voxloom should narrate, with the *download* permission. (Keys are shown once; store it as a file.)
2. Configure:

```toml
[source]
kind = "bookorbit"
base_url = "https://books.example.com"
api_key = { file = "/run/credentials/voxloom.service/bookorbit-key" }
library_ids = [1]
skip_if_audiobook = true     # ignore books that already have an audio file
```

3. Set `worker.sync_interval_secs` for background polling, or call `POST /api/v1/books/sync`.
4. Voxloom downloads the ebook with `GET /api/v1/books/files/{id}/download` only when a job runs, never touching BookOrbit's database or files.

**Linking back.** Voxloom does not write into BookOrbit. Each completed job records the Audiobookshelf item URL:
`GET /api/v1/media?book_id=<voxloom book id>`. To associate it with the BookOrbit book, use BookOrbit's own features (for
example its Audiobookshelf import or book linking) or add the URL to the book's notes manually. When BookOrbit documents an
upload contract for audio files, a publisher can be added behind the same port.

BookOrbit is AGPL-3.0; Voxloom only calls its API.
