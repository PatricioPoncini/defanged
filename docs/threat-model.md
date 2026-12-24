# Threat model

Status: the sandbox and the worker protocol are implemented and tested. The worker opens images and PDFs. It limits the size of documents, images and rendered pages, and the UI limits how long each step may take. Nothing enforces a total memory limit yet. Update this document whenever the sandbox, IPC or worker changes.

## What we protect

- The user's files, credentials and browser data.
- The user's network identity: opening a file must not reveal it was opened.
- The integrity of the user's system and session.

## Attacker

The attacker fully controls the opened file and knows how Defanged works. We assume they can exploit a parser bug and **run arbitrary code inside the worker**.

They do not control the operating system, the Defanged binaries or the UI process before the file is opened.

## Trust boundaries

1. **File to worker.** All file content is hostile. Only the worker interprets it, after the sandbox is active.
2. **Worker to UI.** All worker messages are hostile. The UI validates type, size and range before allocating memory. `defanged-ipc` implements this: a rendered page is limited to 128 MiB of pixels, and errors carry fixed codes instead of text from the worker. `defanged-supervisor` also rejects messages out of order and pages that were not requested, and kills the worker.
3. **Worker to operating system.** The sandbox limits what a compromised worker can do.

## Guarantees

| A compromised worker cannot | Linux | macOS |
|---|---|---|
| Open files by path | Landlock + seccomp | Seatbelt |
| Use the network | seccomp, with Landlock where supported | Seatbelt |
| Start other programs or signal them | seccomp + Landlock | Seatbelt |
| Contact system services, such as the clipboard | seccomp | Seatbelt |
| Use files the UI left open | Descriptors closed at startup | Descriptors closed at startup |
| Create executable memory | seccomp | **No guarantee** |
| Keep the UI waiting | Time limit per step, then the worker is killed | Same as Linux |
| Exhaust memory (planned) | Resource limits + UI supervision | UI supervision; OS limits are weaker |

The first forbidden system call kills the worker on Linux. On macOS the operation fails and the worker keeps running.

If the sandbox cannot be fully activated, the file is not opened.

The worker starts with an empty environment. Time limits apply while the UI waits for an answer, so a compromised worker can use the processor between requests until the document is closed.

### Differences between systems

- Landlock alone leaves UDP, Unix sockets, signals and file metadata reachable at ABI 4. On Linux, those guarantees rest on seccomp only.
- macOS has no direct seccomp equivalent, so a compromised worker may reach more of the kernel there.
- Seatbelt is deprecated, and its profile language is not publicly documented by Apple. Behavior may change between macOS versions.

## Out of scope

- Vulnerabilities in the kernel or the OS sandbox itself.
- Vulnerabilities in the GPU driver or compositor when displaying validated pixels.
- Systems that are already compromised.
- Hardware side channels.
- Another program running as the user that replaces the installed worker.
- Deceptive content, such as a phishing message or QR code shown in the document.
- Opening the original file in another application.

## Residual risk

Defanged reduces the impact of a malicious file. It does not detect malware and cannot make a file safe.
