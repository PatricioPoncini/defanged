//! Worker process that interprets untrusted files inside the sandbox.
//!
//! Standard input is the document and standard output carries events. Document
//! handling is not implemented yet.
#![forbid(unsafe_code)]

use std::io::{self, Write};
use std::process::ExitCode;

use defanged_ipc::{FailureCode, WorkerEvent};

fn main() -> ExitCode {
    // Nothing may be read from the document before this succeeds.
    let sandbox = defanged_sandbox::prepare().and_then(defanged_sandbox::Prepared::activate);
    let event = match sandbox {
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
