//! The worker must report an active sandbox, or refuse to read the document.
#![expect(
    clippy::unwrap_used,
    reason = "a panic in a test is a failure, and helpers fall outside clippy's test detection"
)]

use std::fs::File;
use std::io::{Seek, Write};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

use defanged_ipc::{FailureCode, WorkerEvent};

const WORKER: &str = env!("CARGO_BIN_EXE_defanged-worker");

/// Runs the worker on a decoy document. Returns its output and how many bytes
/// of the document it read.
fn run(mut command: Command) -> (Output, u64) {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let name = format!(
        "defanged-document-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let path = std::env::temp_dir().join(name);
    let mut document = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    document.write_all(b"decoy").unwrap();
    document.rewind().unwrap();

    let output = command
        .env_clear()
        .stdin(Stdio::from(document.try_clone().unwrap()))
        .output()
        .unwrap();
    // The descriptor shares its offset with the worker, so any read moves it.
    (output, document.stream_position().unwrap())
}

fn assert_only_event(output: &Output, expected: &WorkerEvent) {
    let mut events = output.stdout.as_slice();
    let event = WorkerEvent::read_from(&mut events).unwrap();
    assert_eq!(event.as_ref(), Some(expected), "{output:?}");
    assert_eq!(WorkerEvent::read_from(&mut events).unwrap(), None);
}

fn assert_refuses(command: Command) {
    let (output, bytes_read) = run(command);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert_only_event(
        &output,
        &WorkerEvent::Failed(FailureCode::SandboxUnavailable),
    );
    assert_eq!(bytes_read, 0);
}

#[test]
fn reports_ready_when_the_sandbox_is_active() {
    let (output, _) = run(Command::new(WORKER));
    assert!(output.status.success(), "{output:?}");
    assert_only_event(&output, &WorkerEvent::Ready);
}

/// A process can only enter Seatbelt once, so a second sandbox must fail.
#[cfg(target_os = "macos")]
#[test]
fn refuses_when_seatbelt_fails() {
    let mut command = Command::new("/usr/bin/sandbox-exec");
    command.args(["-p", "(version 1)(allow default)", WORKER]);
    assert_refuses(command);
}

#[cfg(target_os = "linux")]
mod linux {
    use std::io::Error;
    use std::os::unix::process::CommandExt;

    use seccompiler::{BpfProgram, SeccompAction, SeccompFilter};

    use super::*;

    /// Worker for which `call` fails as if the kernel did not support it.
    #[expect(unsafe_code, reason = "pre_exec is the only hook before exec")]
    fn worker_without(call: libc::c_long) -> Command {
        let filter: BpfProgram = SeccompFilter::new(
            [(call, Vec::new())].into(),
            SeccompAction::Allow,
            SeccompAction::Errno(libc::ENOSYS.unsigned_abs()),
            std::env::consts::ARCH.try_into().unwrap(),
        )
        .unwrap()
        .try_into()
        .unwrap();
        let mut command = Command::new(WORKER);
        // SAFETY: the closure only makes system calls with memory prepared
        // before the fork.
        unsafe {
            command.pre_exec(move || {
                seccompiler::apply_filter(&filter).map_err(|_| Error::last_os_error())
            });
        }
        command
    }

    #[test]
    fn refuses_without_landlock() {
        assert_refuses(worker_without(libc::SYS_landlock_create_ruleset));
        assert_refuses(worker_without(libc::SYS_landlock_restrict_self));
    }

    #[test]
    fn refuses_without_seccomp() {
        assert_refuses(worker_without(libc::SYS_seccomp));
    }

    #[test]
    fn refuses_when_descriptors_cannot_be_closed() {
        assert_refuses(worker_without(libc::SYS_close_range));
    }
}
