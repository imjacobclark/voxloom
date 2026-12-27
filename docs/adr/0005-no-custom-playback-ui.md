# ADR-0005: No custom playback or library UI

**Status:** accepted

Playback, library browsing, progress sync and podcast RSS are Audiobookshelf's job; ebook management is BookOrbit's. Voxloom
ships a tiny, dependency-free operations console (jobs, failures, retry/cancel/regenerate, integration health) served with a strict
Content-Security-Policy and no inline script.
