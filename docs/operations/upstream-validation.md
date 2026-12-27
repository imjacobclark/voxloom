# Validating upstream contracts

Voxloom's adapters encode assumptions about upstream HTTP APIs. Before each release, and whenever you upgrade an upstream:

| Upstream | What to check | Where |
| --- | --- | --- |
| Audiobookshelf | `POST /api/upload` field names (`title`, `author`, `library`, `folder`), 409 on an existing folder, `GET /api/libraries/{id}/search` shape, `POST /api/libraries/{id}/scan` | `tests/contract/mod.rs` |
| BookOrbit | `/api/docs-json` for `POST /libraries/{id}/books`, `BookCard`, file download route | `tests/contract/mod.rs` |
| ebook2audiobook / podcast-creator | Your `args` template matches the installed version's headless flags | your config |

If a contract differs, update the adapter **and** its contract test together; never loosen a test to match a guess.
