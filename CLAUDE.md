# Defanged

Desktop viewer for opening suspicious PDFs and images without letting them touch the user's files or the network. Linux and macOS. Free and open source.

- `PLAN.md`: phases and acceptance criteria. Read it before starting any phase.
- `docs/threat-model.md`: what we defend against and what we do not. Read it before touching the worker, sandbox or IPC.

## Language

Chat with the user in Spanish. Everything in the repository is in English: code, comments, docs, configs, app text and suggested commit messages.

## Workflow

- Work on one phase at a time. When it is done, run the verification commands, show the real output and wait for the user's OK.
- When closing a phase, briefly explain the decisions made and which parts the user should read. The user always reviews sandbox code.
- If something in the plan is not feasible or should change, say so before writing code.
- Do not publish anything (releases, crates, issues, PRs) unless asked.

## Git

Never run `git commit`, `git push`, `git tag` or anything that rewrites history. The user does that.

Suggest one commit per phase, once the phase is done and verified. Do not split it by file or by intermediate change. Give the exact files to stage and a message following Conventional Commits. Work outside a phase, such as a standalone fix, gets a single commit when it is finished.

- Format: `type(scope): description`, imperative mood, subject of 72 characters or fewer.
- Types: `feat`, `fix`, `docs`, `refactor`, `test`, `perf`, `build`, `ci`, `chore`.
- Scopes: `ui`, `worker`, `sandbox`, `ipc`, `deps`. Omit the scope if none fits.
- Pick the type that describes the main outcome of the phase.
- Use the body to summarize the main changes and explain why. Mark breaking changes with `!`.

## Architecture

| Crate | Role | Trust |
|---|---|---|
| `defanged` | UI. Chooses files and displays pixels | Trusted |
| `defanged-supervisor` | Opens files without reading them, starts the worker, validates its answers and kills it | Trusted code, hostile input |
| `defanged-worker` | Interprets files and renders them to pixels | Hostile once it reads input |
| `defanged-ipc` | Bounded message protocol between the two | Trusted code, hostile input |
| `defanged-sandbox` | Landlock + seccomp on Linux, Seatbelt on macOS | Trusted |
| `sandbox-probe` | Attempts forbidden operations for the isolation tests. Never shipped | Test only |

The worker receives the document as standard input and a socket to the UI as standard output. On Linux it cannot close descriptors after activation, so dropping a `File` there kills it.

All OS-specific sandbox code lives in `defanged-sandbox`, behind one shared API: `prepare()` first in `main`, then `activate()`.

## Security rules (non-negotiable)

1. No byte of an opened file is interpreted outside `defanged-worker`. The UI does not parse PDFs, images, metadata or thumbnails.
2. The worker activates the full platform sandbox **before** interpreting the first byte.
3. If the sandbox cannot be fully activated, the file is not opened. There is no degraded mode and no option to skip it.
4. The UI treats everything the worker sends as hostile: validate type, size and range before allocating memory.
5. Widening the sandbox (a syscall, a Landlock right, a Seatbelt rule) requires explaining to the user why it is needed and adding or updating a test. Never widen it just to make something pass.
6. Never weaken, skip or delete an isolation test to make the suite pass.
7. Tests use decoy files in temporary directories. Never read the user's keys, cookies or personal files.
8. Never download real malware. Test files are generated or come from public test corpora.
9. `unsafe` is denied by default. If it is required, put it in a minimal module with a `SAFETY:` comment and tell the user.
10. Never promise "100% safe" in the app, the README or any other text.
11. Logs and errors never include file contents or full paths of opened files.
12. Every security fix starts with a regression test that fails without the fix.
13. If one OS cannot provide a guarantee the other does, document it in the threat model. Never present them as equivalent.

## Rust

- Edition 2024, with the toolchain pinned in `rust-toolchain.toml`.
- Libraries return typed errors (`thiserror`). Outside tests, avoid `unwrap`, `expect`, `panic!` and unchecked indexing.
- On untrusted values, use `checked_*` arithmetic and `try_from`. Never use numeric `as` casts there.
- Use newtypes and enums to make invalid states unrepresentable.
- Every crate except `defanged-sandbox` and `sandbox-probe` declares `#![forbid(unsafe_code)]`.
- Public APIs are documented, including `# Errors` and `# Safety` where they apply.
- Silence a lint only at the narrowest scope, using `#[expect(..., reason = "...")]`.

## Dependencies

Ask before adding one. Cover why it is needed, maintenance status, license, `unsafe` usage and whether it runs in the UI or the worker. Prefer `default-features = false`. Keep `Cargo.lock` under version control. Do not silence a `cargo deny` finding without the user's OK and a written reason.

## Testing

- Unit tests for logic, property tests for the IPC round trip, and fuzzing for the IPC decoder.
- Isolation tests run on each OS and prove that forbidden operations fail. Include a control showing that the same operation works without the sandbox.
- After changing the sandbox or its tests, break the sandbox on purpose in a copy (allow a syscall, add a Seatbelt rule, skip a step) and confirm that a test fails.
- Landlock and seccomp do not exist on macOS. Run Linux tests in a Lima VM, not in Docker, whose own seccomp profile can hide failures.
- If a test did not run on a platform, say so. Never report it as passing.

## Verification

Run on both Linux and macOS (`cargo deny` only needs to run once):

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny check
```

When a change touches `defanged-ipc`, also fuzz the decoder (needs `cargo-fuzz` and a nightly toolchain, used only for this):

```bash
cargo +nightly fuzz run ipc_decode -- -max_total_time=60
```

When a change touches how documents are parsed, or updates `hayro` or `image`, fuzz the parsers for 10 minutes. This runs outside the sandbox, so only use generated files or public corpora as seeds. Timeouts and memory exhaustion are expected, and the worker limits must stop them. Memory corruption is not:

```bash
cargo +nightly fuzz run document -- -fork=4 -ignore_timeouts=1 -ignore_ooms=1 -timeout=20 -rss_limit_mb=2560 -max_total_time=600
```

For Linux, prefix the command from the project root. The VM mounts only this project, read-only, and builds in its own disk:

```bash
limactl shell --workdir "$PWD" defanged env CARGO_TARGET_DIR=/var/tmp/defanged-target bash -lc 'cargo test --workspace --locked'
```

To create the VM, then install `build-essential` and rustup inside it:

```bash
limactl start --name=defanged --cpus=4 --memory=4 --disk=20 --containerd=none --mount-only "$PWD" template:ubuntu-24.04
```

## Definition of done

- The phase's acceptance criteria are met and verification passes on both systems.
- New behavior has tests, including the failure paths.
- Docs and the threat model match the code.
- The phase's commit has been suggested, not created.
