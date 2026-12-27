# ADR-0004: Command-based generators

**Status:** accepted

Audiobook and podcast synthesis are long-running upstream programs. `CommandGenerator` runs a configured program with
argument templates (`{input}`, `{output_dir}`, `{language}`, `{voice}`, `{title}`), with no shell, a cleared environment, a
timeout and bounded captured output. Output goes to a partial directory and is renamed atomically. FFprobe (optional)
verifies playable duration and feeds the TTS-throughput metric.

Cancelling a running generation takes effect at the next stage boundary; killing the child mid-run happens on shutdown or timeout.
