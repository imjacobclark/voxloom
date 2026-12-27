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
| vLLM-Omni (alternative S2 Pro runtime) | Apache-2.0 | Serves the weights over an OpenAI-compatible API. |

Models and voices:

* **Voxloom ships none** and never redistributes weights or voice samples.
* XTTS v2 (ebook2audiobook default) is under the Coqui Public Model License, non-commercial.
* **Fish Audio S2 Pro** (`fishaudio/s2-pro`): open weights, publicly downloadable from Hugging Face without a gate, under the
  **Fish Audio Research License** (`license: other`). That licence allows research and non-commercial use; **commercial use needs a
  separate licence from Fish Audio**, and it carries distribution and attribution terms. It is open-weight but not OSI-open.
  Voxloom can pull it for you (see below) but only after you record that you accepted the licence, and it never redistributes it.
* Kokoro-82M (`hexgrad/Kokoro-82M`) weights are Apache-2.0 per the model card; confirm for the revision you pull.
* Voice samples used for cloning must be ones you have the right to use.

## Automatic model download

* NixOS: `services.voxloom.models.huggingface = [ "fishaudio/s2-pro" ];` plus
  `services.voxloom.models.acceptedLicences = [ "fish-audio-research-license" ];`. Evaluation fails if a model's licence is not
  accepted. A hardened `voxloom-models.service` oneshot runs `hf download` into `models.directory`; an optional `hf-token`
  credential is supported for gated models.
* Elsewhere: `scripts/fetch-models.sh --accept-licence fish-audio-research-license fishaudio/s2-pro`.
* Models absent from the built-in table are refused until someone reviews their licence and adds them.

Not legal advice. Re-verify before each release.
