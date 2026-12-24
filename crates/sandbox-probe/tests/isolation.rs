//! Isolation tests. Each forbidden operation must work without the sandbox, which
//! proves the probe is valid, and be blocked inside it.
//!
//! Never weaken, skip or delete one of these tests to make the suite pass.
#![expect(
    clippy::unwrap_used,
    reason = "a panic in a test is a failure, and helpers fall outside clippy's test detection"
)]

use std::fs::File;
use std::net::{TcpListener, UdpSocket};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixListener;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

/// Temporary directory with a decoy file.
struct Decoy(PathBuf);

impl Decoy {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "defanged-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let directory = std::env::temp_dir().join(name);
        std::fs::create_dir(&directory).unwrap();
        // On macOS the temporary directory is behind a symbolic link. Without
        // resolving it, a denied link lookup would hide a missing write rule.
        let decoy = Self(directory.canonicalize().unwrap());
        std::fs::write(decoy.file(), "decoy").unwrap();
        decoy
    }

    fn file(&self) -> PathBuf {
        self.0.join("decoy.txt")
    }
}

impl Drop for Decoy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn probe(mode: &str, operation: &str, argument: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_sandbox-probe"));
    command
        .args([mode, operation, argument])
        .env_clear()
        .stdin(Stdio::null());
    command
}

fn assert_allowed(mut control: Command) {
    let output = control.output().unwrap();
    assert!(output.status.success(), "control failed: {output:?}");
}

fn assert_blocked(mut sandboxed: Command) {
    let output = sandboxed.output().unwrap();
    assert!(
        output.stdout.starts_with(b"sandbox active\n"),
        "sandbox did not activate: {output:?}"
    );
    assert_denied(&output);
}

/// The first forbidden system call must kill the process, without a core dump.
#[cfg(target_os = "linux")]
fn assert_denied(output: &Output) {
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(output.status.signal(), Some(libc::SIGSYS), "{output:?}");
    assert!(!output.status.core_dumped());
}

#[cfg(target_os = "macos")]
fn assert_denied(output: &Output) {
    assert_eq!(output.status.code(), Some(10), "{output:?}");
}

fn check(operation: &str, argument: &str) {
    assert_allowed(probe("control", operation, argument));
    assert_blocked(probe("sandboxed", operation, argument));
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn blocks_reading_files() {
    check("read-file", text(&Decoy::new().file()));
}

#[test]
fn blocks_writing_files() {
    check("write-file", text(&Decoy::new().file()));
}

#[test]
fn blocks_creating_files() {
    let decoy = Decoy::new();
    let (control, sandboxed) = (decoy.0.join("control"), decoy.0.join("sandboxed"));
    assert_allowed(probe("control", "create-file", text(&control)));
    assert!(control.exists());
    assert_blocked(probe("sandboxed", "create-file", text(&sandboxed)));
    assert!(!sandboxed.exists());
}

#[test]
fn blocks_deleting_files() {
    let decoy = Decoy::new();
    assert_blocked(probe("sandboxed", "delete-file", text(&decoy.file())));
    assert!(decoy.file().exists());
    assert_allowed(probe("control", "delete-file", text(&decoy.file())));
}

#[test]
fn blocks_reading_metadata() {
    check("stat-file", text(&Decoy::new().file()));
}

#[test]
fn blocks_listing_directories() {
    check("list-directory", text(&Decoy::new().0));
}

/// A file the parent left open must not be readable in the worker.
#[test]
fn closes_inherited_descriptors() {
    let decoy = Decoy::new();
    let file = File::open(decoy.file()).unwrap();
    // A number high enough that nothing else in this process is using it.
    let with_descriptor_100 = |mode| {
        let source = file.as_raw_fd();
        let mut command = probe(mode, "read-descriptor-100", "");
        #[expect(unsafe_code, reason = "pre_exec is the only hook before exec")]
        // SAFETY: the closure only calls dup2, which is async-signal-safe, and
        // `file` stays open until the command has run.
        unsafe {
            command.pre_exec(move || {
                if libc::dup2(source, 100) == 100 {
                    Ok(())
                } else {
                    Err(std::io::Error::last_os_error())
                }
            });
        }
        command
    };
    assert_allowed(with_descriptor_100("control"));

    let output = with_descriptor_100("sandboxed").output().unwrap();
    let expected = format!("sandbox active\nerrno {}\n", libc::EBADF);
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
}

#[test]
fn blocks_tcp_connections() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    check("tcp-connect", &listener.local_addr().unwrap().to_string());
}

#[test]
fn blocks_tcp_listening() {
    check("tcp-listen", "");
}

#[test]
fn blocks_udp() {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    check("udp-send", &socket.local_addr().unwrap().to_string());
}

#[test]
fn blocks_unix_sockets() {
    let decoy = Decoy::new();
    let path = decoy.0.join("s");
    let _listener = UnixListener::bind(&path).unwrap();
    check("unix-connect", text(&path));
}

#[test]
fn blocks_running_programs() {
    check("run-program", "");
}

#[test]
fn blocks_forking() {
    check("fork", "");
}

#[test]
fn blocks_signaling_other_processes() {
    check("signal", &std::process::id().to_string());
}

/// Allocation fails instead of killing the process, on both systems.
#[test]
fn limits_memory() {
    assert_allowed(probe("control", "allocate-4-gib", ""));
    let output = probe("sandboxed", "allocate-4-gib", "").output().unwrap();
    let expected = format!("sandbox active\nerrno {}\n", libc::ENOMEM);
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
}

#[test]
fn blocks_raising_the_memory_limit() {
    check("raise-memory-limit", "");
}

#[cfg(target_os = "linux")]
mod linux {
    use super::check;

    /// seccomp must stop sockets when they are created, for every protocol.
    #[test]
    fn blocks_creating_sockets() {
        check("create-socket", "");
    }

    #[test]
    fn blocks_clone3() {
        check("clone3", "");
    }

    #[test]
    fn blocks_io_uring() {
        check("io-uring", "");
    }

    #[test]
    fn blocks_ptrace() {
        check("ptrace", "");
    }

    #[test]
    fn blocks_executable_memory() {
        check("map-executable", "");
        check("make-executable", "");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn blocks_system_services() {
    check("pasteboard-service", "");
}

/// The sandbox must leave the worker what it needs.
#[test]
fn allows_reading_stdin_and_allocating_memory() {
    let decoy = Decoy::new();
    let mut read = probe("sandboxed", "read-stdin", "");
    read.stdin(File::open(decoy.file()).unwrap());
    assert_allowed(read);
    assert_allowed(probe("sandboxed", "allocate", ""));
}
