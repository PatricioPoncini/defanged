//! Worker process that interprets one untrusted file inside the sandbox.
//!
//! Standard input is the document. Standard output is a socket that carries
//! events to the UI and requests from it. The worker exits when the UI closes
//! the socket, or after reporting a failure.
//!
//! On Linux the sandbox forbids closing descriptors, so nothing here may drop
//! one after activation.
#![forbid(unsafe_code)]

mod document;
mod pdf;
mod picture;

use std::fs::File;
use std::io::{self, Read, Write};
use std::mem::ManuallyDrop;
use std::os::fd::AsFd;
use std::process::ExitCode;

use defanged_ipc::{FailureCode, RenderRequest, WorkerEvent};

use document::Document;

/// Maximum size of a document.
const MAX_DOCUMENT_BYTES: u64 = 512 * 1024 * 1024;

/// Why the worker stopped early.
enum Stop {
    /// Something to report to the UI.
    Failure(FailureCode),
    /// The UI is gone or broke the protocol, so there is no one to report to.
    Channel,
}

fn main() -> ExitCode {
    // Nothing may be read from the document before this succeeds.
    let Some(channel) = enter_sandbox() else {
        let failure = WorkerEvent::Failed(FailureCode::SandboxUnavailable);
        // The exit code already reports the failure if this cannot be sent.
        let _ = failure.write_to(&mut io::stdout());
        return ExitCode::FAILURE;
    };
    match serve(&channel) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Stop::Failure(code)) => {
            let _ = send(&channel, &WorkerEvent::Failed(code));
            ExitCode::FAILURE
        }
        Err(Stop::Channel) => ExitCode::FAILURE,
    }
}

/// Activates the sandbox and returns the channel to the UI.
fn enter_sandbox() -> Option<ManuallyDrop<File>> {
    let prepared = defanged_sandbox::prepare().ok()?;
    let channel = io::stdout().as_fd().try_clone_to_owned().ok()?;
    let channel = ManuallyDrop::new(File::from(channel));
    prepared.activate().ok()?;
    Some(channel)
}

fn serve(channel: &File) -> Result<(), Stop> {
    send(channel, &WorkerEvent::Ready)?;
    let document = Document::open(read_document()?).map_err(Stop::Failure)?;
    let pages = document.page_count().map_err(Stop::Failure)?;
    send(channel, &WorkerEvent::Opened(pages))?;

    let mut requests = channel;
    while let Some(request) = RenderRequest::read_from(&mut requests).map_err(|_| Stop::Channel)? {
        if !pages.contains(request.page) {
            return Err(Stop::Channel);
        }
        let image = document
            .render(request.page, request.bounds)
            .map_err(Stop::Failure)?;
        let index = request.page;
        send(channel, &WorkerEvent::Page { index, image })?;
    }
    Ok(())
}

fn read_document() -> Result<Vec<u8>, Stop> {
    let mut data = Vec::new();
    // Read one byte past the limit to tell a full document from a larger one.
    let read = io::stdin()
        .lock()
        .take(MAX_DOCUMENT_BYTES.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(|_| Stop::Failure(FailureCode::Internal))?;
    if u64::try_from(read).is_ok_and(|read| read <= MAX_DOCUMENT_BYTES) {
        Ok(data)
    } else {
        Err(Stop::Failure(FailureCode::LimitExceeded))
    }
}

fn send(mut channel: &File, event: &WorkerEvent) -> Result<(), Stop> {
    event.write_to(&mut channel).map_err(|_| Stop::Channel)?;
    channel.flush().map_err(|_| Stop::Channel)
}
