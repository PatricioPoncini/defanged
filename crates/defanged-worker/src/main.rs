//! Worker process that interprets untrusted files inside the sandbox.
//!
//! Events are written to standard output. File handling is not implemented yet.
#![forbid(unsafe_code)]

use std::io::{self, Write};
use std::process::ExitCode;

use defanged_ipc::{FailureCode, WorkerEvent};

fn main() -> ExitCode {
    // Nothing may be read from the document before this succeeds.
    let event = match defanged_sandbox::activate() {
        Ok(()) => WorkerEvent::Ready,
        Err(_) => WorkerEvent::Failed(FailureCode::SandboxUnavailable),
    };
    let sent = send(&event).is_ok();
    if sent && event == WorkerEvent::Ready {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn send(event: &WorkerEvent) -> io::Result<()> {
    let mut out = io::stdout().lock();
    event.write_to(&mut out)?;
    out.flush()
}
