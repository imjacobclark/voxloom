# ADR-0003: BookOrbit integration

**Status:** accepted

The supported library application is [BookOrbit](https://github.com/bookorbit/bookorbit) (AGPL-3.0). Voxloom only talks to
it over HTTP, never linking or copying its code. A watched-folder source covers any other library that can export files.

**Verified from BookOrbit's repository (docs/API_KEYS.md, packages/types, controllers):**

* Authentication with an API key (`bok_…`) as `Authorization: Bearer`, on `/api/v1`. Keys can be read-only and limited to libraries.
* `POST /api/v1/libraries/{id}/books` (paged query, 0-based pages, size ≤ 200; permitted for read-only keys) returning cards with `id`, `title`, `authors`, `language`, `files[{id, format}]`.
* `GET /api/v1/books/files/{fileId}/download` to fetch a file (needs the download permission).
* `GET /api/v1/auth/me` to validate a key.
* OpenAPI JSON is served at `/api/docs-json`.

**Not available / not used:** no webhooks were found (only Socket.IO gateways), so new books are found by **polling**. Uploading
generated audio back (`POST /api/v1/books/{id}/files`) exists, but its multipart contract is not documented, so it is **not
used**. Instead Voxloom records the Audiobookshelf item URL on each media record (`GET /api/v1/media?book_id=`), which is the
documented link between the BookOrbit book and its Audiobookshelf item. BookOrbit also offers an Audiobookshelf import and
book linking in its own UI, which an operator can use manually.

**Revisit:** when BookOrbit documents webhooks or the file-upload contract, add them behind the existing `BookSource` port with contract tests.
