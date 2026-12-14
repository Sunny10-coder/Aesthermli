# Security policy

## Supported versions

| Version | Supported |
|---|---|
| 0.1.0 (the `version` in the workspace `Cargo.toml`) | Yes. This is the only version in the tree. |
| Any other version | No. There are no git tags and no GitHub Releases. |

Security fixes land on `main`. The Windows shell is written for Windows 10 1809 or newer. Installer builds are unsigned.

## Reporting a vulnerability

Report vulnerabilities privately through GitHub Security Advisories:

https://github.com/Sunny10-coder/Aesthermli/security/advisories/new

Use **Report a vulnerability** (private vulnerability reporting). Do not open a public GitHub issue, and do not post a proof of concept on a pull request.

Include:

- The commit SHA and whether you ran `aether-shell` or a library crate.
- The operating system.
- What an attacker can do (launch a process, read the index, appear in a capture, delete a path) and the steps to reproduce.
- The crate you believe is responsible (`aether-launcher`, `aether-files`, `aether-ext`, `aether-platform`, or another).

Someone maintaining the repository will answer on the advisory. There is no separate security email for this project.

Local threat notes (process spawning, deletes, capture exclusion, the extension host) are in [docs/SECURITY.md](docs/SECURITY.md).
