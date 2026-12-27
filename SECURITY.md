# Security policy

## Reporting a vulnerability

Please report vulnerabilities privately through GitHub's **Report a vulnerability** (private security advisory) on this
repository. Do not open a public issue. Include the version, configuration shape (without secrets) and reproduction steps.

You can expect an acknowledgement within a few days. Fixes are released with an advisory and a changelog entry.

## Supported versions

Only the latest release receives security fixes while the project is pre-1.0.

## Design notes

See the [threat model](docs/security/threat-model.md). Highlights: loopback by default, token authentication, secrets by
file reference only, no shell execution, systemd sandboxing, and untrusted treatment of ebooks and generated text.
