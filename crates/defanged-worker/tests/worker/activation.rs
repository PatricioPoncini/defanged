//! The worker must report an active sandbox, or refuse to read the document.

use std::process::Command;

use crate::common::{WORKER, Worker};
use defanged_ipc::{FailureCode, WorkerEvent};

fn assert_refuses(command: Command) {
    let mut worker = Worker::start(command, b"decoy");
    assert_eq!(
        worker.event(),
        Some(WorkerEvent::Failed(FailureCode::SandboxUnavailable))
    );
    let (status, bytes_read) = worker.finish();
    assert_eq!(status.code(), Some(1));
    assert_eq!(bytes_read, 0);
}

#[test]
fn reports_ready_before_reading_the_document() {
    let mut worker = Worker::start(Command::new(WORKER), b"decoy");
    assert_eq!(worker.event(), Some(WorkerEvent::Ready));
    assert_eq!(
        worker.event(),
        Some(WorkerEvent::Failed(FailureCode::UnsupportedFormat))
    );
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
