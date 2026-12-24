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

#### Results (2026-12-24)

Tested on macOS 27.2 (arm64) and Ubuntu 24.04 in Lima (kernel 6.8, arm64). x86_64 has not been tested.

**Sandbox.** Every probe succeeded in the unsandboxed control.

| Probe | Landlock ABI 4 only | Landlock + seccomp | Seatbelt `(deny default)` |
|---|---|---|---|
| Read, write or list files by path | Denied | Denied | Denied |
| `stat` a file | **Allowed** | Denied | Denied |
| TCP connect and listen | Denied | Denied | Denied |
| UDP, Unix sockets | **Allowed** | Denied | Denied |
| Start a program | Denied | Denied | Denied |
| `fork`, signal the parent | **Allowed** | Denied | Denied |
| io_uring, ptrace, executable memory | **Allowed** | Denied | Not tested |

Reading the inherited descriptor and allocating 256 MiB still work in both sandboxes. With the seccomp action set to kill, the first forbidden syscall ends the process.

**PDF engines.** hayro 0.10.0 against PDFium build 8230 (pdfium-render 0.9.8). Up to three pages per file at 72 dpi, one sandboxed process per file, 15 s limit. The pdf.js corpus favors hayro and the PDFium corpus favors PDFium, because each engine tests against its own.

| | hayro | PDFium |
|---|---|---|
| pdf.js corpus, macOS (1134 files) | 1116 rendered, 18 rejected | 1114 rendered, 18 rejected, 2 timeouts |
| PDFium corpus without XFA, macOS (805 files) | 797 rendered, 8 rejected | 800 rendered, 5 rejected |
| Both corpora, Linux with seccomp kill | Same as macOS | 929 of 1939 killed: opens time zone files while rendering |
| CPU per file, macOS, median | 16-21 ms | 23-30 ms |
| Peak memory, macOS, worst file rendered by both | 802 MiB | 489 MiB |
| Implementation | Rust; some dependencies use `unsafe` | C++ binary plus an FFI wrapper |

- Where both engines rendered a file, 93% of files had at most 1% of 8x8 blocks visibly different. The remaining differences go both ways.
- Neither engine crashed on its own. The Linux kills could probably be avoided by loading time zone data before the sandbox starts; this was not attempted.
- hayro needed only `read`, `write`, `brk`, `mmap`, `munmap`, `mremap`, `getrandom` and `exit_group` on a sample file, and ran both corpora with the prototype's 18-syscall allowlist.

**Choices**

- **hayro**: comparable coverage, no C++ parser, no native binary to ship and a smaller syscall list. Known gaps: some Brotli and encrypted files, and some blending and shading cases.
- **Landlock ABI 4** (Linux 6.7) as the minimum: the lowest version we tested, and the first with TCP rules. Newer rights are added when the kernel has them. This excludes stock Debian 12 kernels.
- The worker needs a memory limit: one corpus file took 802 MiB at 72 dpi.

### Phase 1: Foundation

- Workspace with the four crates and shared lints, including `unsafe_code = "deny"`.
- IPC protocol with explicit limits on message size, dimensions and page count.
- CI running on both systems.

**Done when**

- Invalid, truncated and oversized messages are rejected before memory is allocated for them.
- Property tests pass and the decoder survives a 10-minute fuzzing run without crashes.
- CI is green.

### Phase 2: Sandbox

- Final Linux and macOS backends behind one API.
- Isolation test suite that uses decoy files.

**Done when**

- After activation, all of these fail: opening files by path for reading or writing, TCP, UDP, connecting to Unix sockets, and starting processes.
- If any part of the sandbox cannot be activated, the worker exits without reading the file.

#### Results (2026-12-24)

- Linux allows seven system calls, plus `mmap` and `mprotect` without `PROT_EXEC`. Any other call kills the worker. The list is in `defanged-sandbox/src/linux.rs`.
- macOS uses `(deny default)` with no exceptions.
- Inherited descriptors above standard error are closed, and core dumps are disabled.
- hayro gives the same results as in phase 0 under the final Linux sandbox: 1913 of 1939 corpus files open and none is killed.
- The worker cannot close descriptors or start threads on Linux. Later phases must work within that or justify a new system call.

### Phase 3: Images

- PNG, JPEG, GIF and WebP rendering in the worker.

**Done when**

- The public test corpus renders correctly.
- Decompression bombs and corrupt files produce a clear error within the limits.

#### Results (2026-12-24)

- Limits: 512 MiB per document and 64 megapixels per original image, checked from the header before decoding.
- Animations show their first frame. EXIF rotation is applied. Color profiles and gamma are ignored, so some images look lighter or darker than in other viewers.
- Corpus: 363 files from the image crate, PngSuite and libwebp. 349 render with identical pixels on macOS and Linux. The other 14 are invalid on purpose and are rejected.
- Compared with macOS `sips` after removing color metadata, 328 of 330 images match. The other two are animated PNGs, where `sips` shows a frame of the animation. 19 more could not be compared, almost all because of transparency.

### Phase 4: PDF

- Rendering with the engine chosen in phase 0, page navigation and zoom.

**Done when**

- The agreed corpus renders, and known failures are listed.
- Scripts, links, forms and attachments trigger no action.
- The isolation suite still passes with no undocumented permission added.

#### Results (2026-12-24)

- No permission was added on either system. hayro has no support for scripts, links, form actions or attachments, and a test covers each of them.
- Corpus from phase 0, first three pages at up to 1600x1600: 1911 of 1939 files render, with identical pixels on macOS and Linux. No worker crashed, hung or was killed.
- The other 28 fail with a clear error: 11 need a password, 11 are damaged and 6 use unsupported features or are not recognized as PDFs. Two of them opened in phase 0: `bug1606566.pdf` has no PDF header and hayro finds no pages in `poppler-85140-0.pdf`.
- On macOS, the slowest of the first three pages takes 34 ms in the median file, 68 ms at the 95th percentile and 1.7 s at worst. One file needs 890 MiB of memory. Phase 6 must limit both.
- Known display gaps: isolated and knockout transparency groups, some Brotli streams, and some shading and blending cases.
- Passwords cannot be entered yet. Protected files show an error.

### Phase 5: UI

- Open dialog, drag and drop, navigation, zoom and clear error messages.

**Done when**

- The UI stays responsive when a worker hangs, crashes or sends hostile messages.
- Every failure shows a useful message with no file contents or full paths.

#### Results (2026-12-24)

- A new crate, `defanged-supervisor`, starts one worker per document, applies time limits and rejects anything that was not requested. It does not depend on the UI, so it is tested on its own.
- Tests replace the worker with scripts that hang, crash, send bytes slowly, send invalid messages or answer with another page. The window keeps drawing in every case.
- Time limits: 5 s to start, 20 s to open and 20 s per page. Phase 6 must tune them and add a memory limit.
- The real window was checked on macOS and on Linux under X11 with software rendering. Wayland, the open dialog and dropping files still need a manual check.
- If a worker dies while idle, the page stays on screen and the error appears on the next request.
- The interface uses Roboto (Apache-2.0), because the default egui fonts have licenses that `deny.toml` does not allow. It has no glyphs for scripts such as Arabic or Chinese, so file names in them show placeholder boxes.

### Phase 6: Hardening

- Extended fuzzing, tuned resource limits and a full review against the threat model.

**Done when**

- No critical or high-severity finding is open.
- Guarantees and limitations are documented for each system.

#### Results (2026-12-24)

- The kernel limits the worker to 2 GiB of memory on both systems. macOS also enforces `RLIMIT_AS`, but counts the address space that every process reserves at startup, so the limit is set on top of it. Activation fails if the limit has no effect.
- The PDF corpus gives the same results as in phase 4 with the limit active. At the largest zoom, two files need more memory and are closed: `issue19517.pdf` (2.3 GiB) and `tiling-pattern-box.pdf` (4 GiB).
- The time limits stay at 5 s to start and 20 s to open or render. The slowest corpus page takes 7 s at the largest zoom, with other work running.
- A new fuzz target opens and renders files with the worker's own code. In 10 minutes it ran 242,000 inputs with AddressSanitizer, starting from 1634 small corpus files, on macOS. It found no memory corruption and no panic. It found 9 files that take too long and 2 that use too much memory. The limits stop all 11 in the real worker.
- The review against the threat model found no critical or high-severity issue. It added three low-severity limitations for a compromised worker: processor use between requests, surviving a UI crash, and learning the path of the document on macOS.

### Phase 7: Release

- Linux packages, signed and notarized macOS app, checksums, SBOM and third-party license notices, including Roboto and the fonts that hayro embeds.

**Done when**

- The app installs and runs on clean Linux and macOS systems.
- The isolation suite passes against the release binaries.

## Known limitations

- Landlock ABI 4 does not cover UDP, Unix sockets, signals or file metadata. On Linux, seccomp must block them.
- macOS has no direct seccomp equivalent.
- Some valid PDFs need more memory than the limit at the largest zoom.
- The Seatbelt API is deprecated and Apple may change it. It must be retested on each major macOS version.

## Decisions

| Topic | Status |
|---|---|
| Linux sandbox | Landlock + seccomp |
| macOS sandbox | Custom Seatbelt `(deny default)` profile, validated in phase 0 |
| UI toolkit | egui/eframe |
| PDF engine | hayro |
| Minimum Landlock ABI | 4 (Linux 6.7) |
| License | `MIT OR Apache-2.0` |

WebAssembly isolation for the parsers is a possible extra layer after 1.0.
