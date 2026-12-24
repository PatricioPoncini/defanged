# Security policy

## Supported versions

Defanged is in early development and has no releases yet. Do not rely on it for protection.

After the first release, only the latest version will receive security fixes.

## Reporting a vulnerability

Please do not open a public issue. Use **Report a vulnerability** in this repository's **Security** tab on GitHub.

Include:

- The affected version or commit, and your operating system version.
- What an attacker could do.
- Steps to reproduce the problem.

Do not attach live malware. A minimal proof of concept is enough. If the issue needs a specific file, describe it first and we will agree on how to share it.

## Scope

Especially relevant reports include:

- Escaping the worker sandbox.
- Interpreting file content outside the worker, or before the sandbox is active.
- Memory corruption, crashes or resource exhaustion in the UI caused by worker messages.
- File contents or full paths leaking into logs.

A parser crash contained in the worker is a regular bug and can be reported publicly. See the [threat model](docs/threat-model.md) for what is out of scope.
