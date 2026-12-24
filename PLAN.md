# Defanged: project plan

Working rules live in `CLAUDE.md`. Security assumptions live in `docs/threat-model.md`.

## Goal

Let someone open a suspicious PDF or image on Linux or macOS and look at it, while a compromised parser cannot reach their files or the network.

## Non-goals

- Detecting malware or declaring a file safe.
- Editing, printing or converting files.
- Running PDF JavaScript, following links, submitting forms or opening attachments.
- Windows support before 1.0.

## Architecture

| Crate | Role |
|---|---|
| `defanged` | egui/eframe UI. Opens files, supervises the worker, displays pixels |
| `defanged-worker` | Interprets files and renders them |
| `defanged-ipc` | Bounded message protocol |
| `defanged-sandbox` | Landlock + seccomp on Linux, Seatbelt on macOS |

How a file is opened:

1. The UI opens the file read-only, without interpreting it.
2. It starts a new worker with a clean environment, the file descriptor and the IPC channel. No other descriptors are inherited.
3. The worker activates the sandbox and reports success. On failure it exits and the file is not opened.
4. The worker interprets the file and sends back bounded RGBA pixels.
5. The UI validates each message before allocating memory, then displays the pixels.
6. The UI kills the worker if it exceeds its time or memory limits, or when the file is closed.

## Phases

A phase is complete only when its criteria are met on both Linux and macOS.

### Phase 0: Validation

Throwaway prototypes to settle the risky unknowns.

- Set up the Lima VM and document the commands in `CLAUDE.md`.
- Try a custom deny-by-default Seatbelt profile on macOS 27, and Landlock + seccomp on Linux.
- Compare hayro and PDFium inside a sandbox on a public corpus: files rendered, visual errors, speed, memory, required permissions, `unsafe`/C++ surface and packaging.

**Done when**

- On both systems, a sandboxed process cannot read a decoy file or open a network connection, and an unsandboxed control can.
- The PDF engine and minimum Landlock ABI are chosen and the reasons are recorded here.

**Stop if** a custom Seatbelt profile does not work on macOS 27. Evaluate App Sandbox + XPC with the user before continuing.

### Phase 1: Foundation

- Workspace with the four crates and shared lints, including `unsafe_code = "deny"`.
- IPC protocol with explicit limits on message size, dimensions and page count.
- CI running on both systems.

**Done when**

- Invalid, truncated and oversized messages are rejected before memory is allocated for them.
- Property tests pass and the decoder survives an agreed fuzzing run without crashes.
- CI is green.

### Phase 2: Sandbox

- Final Linux and macOS backends behind one API.
- Isolation test suite that uses decoy files.

**Done when**

- After activation, all of these fail: opening files by path for reading or writing, TCP, UDP, connecting to Unix sockets, and starting processes.
- If any part of the sandbox cannot be activated, the worker exits without reading the file.

### Phase 3: Images

- PNG, JPEG, GIF and WebP rendering in the worker.

**Done when**

- The public test corpus renders correctly.
- Decompression bombs and corrupt files produce a clear error within the limits.

### Phase 4: PDF

- Rendering with the engine chosen in phase 0, page navigation and zoom.

**Done when**

- The agreed corpus renders, and known failures are listed.
- Scripts, links, forms and attachments trigger no action.
- The isolation suite still passes with no undocumented permission added.

### Phase 5: UI

- Open dialog, drag and drop, navigation, zoom and clear error messages.

**Done when**

- The UI stays responsive when a worker hangs, crashes or sends hostile messages.
- Every failure shows a useful message with no file contents or full paths.

### Phase 6: Hardening

- Extended fuzzing, tuned resource limits and a full review against the threat model.

**Done when**

- No critical or high-severity finding is open.
- Guarantees and limitations are documented for each system.

### Phase 7: Release

- Linux packages, signed and notarized macOS app, checksums and SBOM.

**Done when**

- The app installs and runs on clean Linux and macOS systems.
- The isolation suite passes against the release binaries.

## Known limitations

- Landlock does not cover all network traffic. On Linux, seccomp must also block socket creation.
- macOS has no direct seccomp equivalent, and its memory limits are weaker. The UI must monitor the worker and kill it.
- The Seatbelt API is deprecated and Apple may change it. It must be retested on each major macOS version.

## Decisions

| Topic | Status |
|---|---|
| Linux sandbox | Landlock + seccomp |
| macOS sandbox | Custom Seatbelt profile, pending phase 0 |
| UI toolkit | egui/eframe |
| PDF engine | hayro or PDFium, decided in phase 0 |
| Minimum Landlock ABI | Decided in phase 0 |
| License | `MIT OR Apache-2.0` |

WebAssembly isolation for the parsers is a possible extra layer after 1.0.
