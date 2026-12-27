# Threat model

Assets: the book library, generated media, API credentials (API token, BookOrbit key, Audiobookshelf token, LLM keys), host resources (CPU, GPU, disk).

| Threat | Mitigation |
| --- | --- |
| **Malicious ebook/PDF** (parser exploits, archive bombs) | Parsing is done by upstream tools, never in the Voxloom process. Input size cap (`max_ebook_bytes`), extension allow-list, generator timeout, systemd sandbox and resource limits. Ebooks are copied to a per-job work directory under a Voxloom-chosen name. |
| **Prompt injection** via book text into the LLM | Book text is data, not instructions. Voxloom never executes model output, never lets it choose commands, URLs, files or providers; profiles reference configured providers by name. Output is only ever written as audio/metadata in the job work dir and validated before publishing. Podcast prompts are the upstream tool's responsibility: pin and review them. |
| **Path traversal** | `safe_join` rejects absolute paths and `..`; symlinks are skipped; canonical paths are re-checked against the library root; BookOrbit file references must be digits; work-dir names derive from UUIDs. |
| **Archive extraction** | Voxloom extracts nothing. Upstream extraction runs inside the sandboxed generator. |
| **Command injection** | No shell. Arguments are separate argv entries; hostile titles are passed as data (tested). Child environment is cleared. |
| **SSRF** | Endpoints come only from operator configuration, are validated (http/https, no embedded credentials, no query/fragment), redirects are never followed, and API requests cannot supply URLs (profiles name providers). Private addresses are allowed because LAN services are legitimate targets. |
| **Resource exhaustion** | Concurrency limit, request body limit and timeout, bounded process output, directory-walk caps, retry budgets, crash-loop detection, systemd `MemoryMax`/`CPUQuota`/`TasksMax`. |
| **Credential leakage** | Secrets by file/env reference only, `Secret` redacts in `Debug`/`Display`, error messages omit headers, provider listing omits credentials, `LoadCredential` in NixOS. gitleaks/talisman in hooks and CI. |
| **Unauthorised media access** | Voxloom serves no media. Bearer-token API (constant-time compare), mandatory for non-loopback binds. Audiobookshelf enforces access to published items. |
| **Browser attacks on the console** | Strict CSP, `textContent` only, no cookies (token in `sessionStorage`), `X-Frame-Options: DENY`, explicit CORS origins (no wildcard). |
| **Supply chain** | cargo-deny, cargo-audit, OSV-Scanner, Trivy, zizmor, Dependabot, SBOMs; GitHub Actions pinned by commit SHA; locked builds. |

Known limits: cancellation of a running generator is cooperative; the console token lives in `sessionStorage`; the shared
API token is a single-user model (no per-user authorisation).
