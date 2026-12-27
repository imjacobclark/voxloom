# ADR-0001: Compose upstream tools instead of reimplementing them

**Status:** accepted

Voxloom wraps ebook2audiobook, podcast-creator/Open Notebook, Ollama or OpenAI-compatible APIs, FFmpeg and Audiobookshelf.
Generation is invoked through a configurable command (`CommandGenerator`) so no upstream flag is hard-coded and tools can
be swapped by configuration. Custom UI is limited to operational concerns.

**Consequences:** upstream behaviour changes can break integrations, so each is pinned and covered by contract tests (see
`docs/operations/upstream-validation.md`). Native HTTP adapters (for example Open Notebook) are added only once the upstream
contract is verified.
