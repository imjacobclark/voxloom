# ADR-0007: Native Open Notebook adapter, plus a podcast-creator wrapper

Status: accepted

## Context
Podcast generation should reuse upstream. Open Notebook (MIT) exposes an HTTP API for podcast episodes; podcast-creator (MIT) is a
Python library with no content CLI.

## Decision
* `OpenNotebookGenerator` talks to Open Notebook's podcast API (verified from source): submit, poll the job, download audio.
  Episode names are `voxloom-<job>[-NNN]`, so a restart reuses the existing episode instead of generating twice; failed episodes
  are deleted before a retry. A grounding suffix is always sent so the script stays faithful to the book.
* Series mode makes one episode per chapter file produced by `TextExtractor` (Calibre `ebook-convert` for non-text formats).
* `tools/podcast-creator/voxloom_podcast_creator.py` is a thin wrapper for operators who run podcast-creator directly, used
  through the generic command generator (`--text {text}` or `--chapters-dir {chapters_dir}`).

## Consequences
Voxloom does no inference or synthesis. The Open Notebook contract is tested with wiremock; a live instance is not part of CI.
Ebook text is untrusted: it is sanitised, size-capped, and never interpreted as instructions.
