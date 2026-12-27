# Licence review

Voxloom's own code: **Apache-2.0**. Rust dependencies are restricted by `deny.toml` to permissive licences (MIT, Apache-2.0,
BSD, ISC, Unicode, Zlib, CDLA-Permissive-2.0); run `cargo deny check licenses`.

Upstream applications (used over their interfaces or as separately installed programs, never linked or bundled):

| Component | Licence (verified from repo LICENSE file) | Notes |
| --- | --- | --- |
| ebook2audiobook | Apache-2.0 | Package metadata elsewhere has been seen to disagree; confirm for the version you deploy. |
| Open Notebook | MIT | |
| podcast-creator | MIT | |
| Ollama | MIT | Individual models carry their own licences. |
| Audiobookshelf | GPL-3.0 | Used via HTTP API only. |
| BookOrbit | AGPL-3.0 | Used via HTTP API only; no code copied. Operators who modify and network-expose BookOrbit have AGPL obligations. |
| FFmpeg / Calibre | LGPL-GPL depending on build / GPL-3.0 | Invoked as external programs. |
| fish-speech (code) | Fish Audio Community License Agreement | Restrictive; read it before commercial use. |
| s2.cpp (Fish S2 Pro runtime) | Fish Audio Research License Agreement | Research licence. |

Models and voices:

* **Voxloom ships none** and never redistributes weights or voice samples.
* XTTS v2 (ebook2audiobook default) is under the Coqui Public Model License, non-commercial.
* Fish Audio S2 Pro weights are under Fish Audio's research/community terms: validate licence and hardware before use.
* Kokoro-82M weights are published separately by their authors; confirm the model card's licence.
* Voice samples used for cloning must be ones you have the right to use.

Not legal advice. Re-verify before each release.
