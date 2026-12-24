//! Runs one worker per document and treats everything it sends as hostile.
//!
//! All blocking work happens in a background thread, so the UI never waits. The
//! worker is killed when it breaks the protocol, exceeds a time limit or its
//! [`Session`] is dropped.
#![forbid(unsafe_code)]

mod channel;

use std::fs::File;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use defanged_ipc::{FailureCode, PageCount, RenderRequest, RgbaImage, WorkerEvent};

/// How long the worker may take for each step.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// To activate the sandbox.
    pub start: Duration,
    /// To read and open the document.
    pub open: Duration,
    /// To render a page.
    pub render: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            start: Duration::from_secs(5),
            open: Duration::from_secs(20),
            render: Duration::from_secs(20),
        }
    }
}

/// Progress of a document.
#[derive(Debug, PartialEq, Eq)]
pub enum Update {
    /// The document is open.
    Opened(PageCount),
    /// A page was rendered. The image fits the bounds of the request.
    Page {
        /// The request this answers.
        request: RenderRequest,
        /// The rendered page.
        image: RgbaImage,
    },
    /// The document was closed. No more updates will follow.
    Failed(Problem),
}

/// Why a document was closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Problem {
    /// The path is not a readable regular file.
    #[error("the file could not be read")]
    Unreadable,
    /// The worker process could not be started.
    #[error("the worker could not be started")]
    NotStarted,
    /// The worker reported a failure.
    #[error("the worker reported a failure: {0:?}")]
    Reported(FailureCode),
    /// The worker exited without explanation.
    #[error("the worker stopped unexpectedly")]
    Crashed,
    /// The worker exceeded a time limit.
    #[error("the worker took too long")]
    TimedOut,
    /// The worker sent something invalid and may be compromised.
    #[error("the worker broke the protocol")]
    BrokeProtocol,
}

/// An open document. Dropping it kills the worker.
#[derive(Debug)]
pub struct Session {
    requests: Sender<RenderRequest>,
    updates: Receiver<Update>,
    channel: UnixStream,
}

impl Session {
    /// Opens `path` with the worker that `command` runs. Returns at once and
    /// calls `notify` from another thread whenever [`Self::poll`] has news.
    ///
    /// # Errors
    ///
    /// Returns [`Problem::NotStarted`] if the system is out of resources. Any
    /// other problem arrives as [`Update::Failed`].
    pub fn open(
        command: Command,
        path: PathBuf,
        limits: Limits,
        notify: impl Fn() + Send + 'static,
    ) -> Result<Self, Problem> {
        let (channel, worker_end) = UnixStream::pair().map_err(|_| Problem::NotStarted)?;
        let (requests, incoming) = mpsc::channel();
        let (outgoing, updates) = mpsc::channel();
        let task = Task {
            channel: channel.try_clone().map_err(|_| Problem::NotStarted)?,
            requests: incoming,
            limits,
            report: move |update| {
                // The session may be gone, and then nobody needs the update.
                let _ = outgoing.send(update);
                notify();
            },
        };
        std::thread::Builder::new()
            .name("worker-supervisor".into())
            .spawn(move || task.run(command, worker_end, &path))
            .map_err(|_| Problem::NotStarted)?;
        Ok(Self {
            requests,
            updates,
            channel,
        })
    }

    /// Asks for a page. If several requests are waiting, only the last is served.
    pub fn render(&self, request: RenderRequest) {
        // If the worker is gone, `poll` already reports why.
        let _ = self.requests.send(request);
    }

    /// Returns the next update, or `None` if there is none yet.
    #[must_use]
    pub fn poll(&self) -> Option<Update> {
        self.updates.try_recv().ok()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Wakes the thread if it is reading. It then kills the worker.
        let _ = self.channel.shutdown(std::net::Shutdown::Both);
    }
}

/// Kills the worker and waits for it, so that no process is left behind.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// State of the background thread.
struct Task<R> {
    channel: UnixStream,
    requests: Receiver<RenderRequest>,
    limits: Limits,
    report: R,
}

impl<R: Fn(Update)> Task<R> {
    fn run(self, command: Command, worker_end: UnixStream, path: &Path) {
        if let Err(problem) = self.drive(command, worker_end, path) {
            (self.report)(Update::Failed(problem));
        }
    }

    fn drive(&self, command: Command, worker_end: UnixStream, path: &Path) -> Result<(), Problem> {
        let document = open_document(path).ok_or(Problem::Unreadable)?;
        let _running = start(command, document, worker_end)?;

        match channel::receive(&self.channel, self.limits.start)? {
            WorkerEvent::Ready => {}
            other => return Err(unexpected(&other)),
        }
        let pages = match channel::receive(&self.channel, self.limits.open)? {
            WorkerEvent::Opened(pages) => pages,
            other => return Err(unexpected(&other)),
        };
        (self.report)(Update::Opened(pages));

        while let Ok(mut request) = self.requests.recv() {
            while let Ok(newer) = self.requests.try_recv() {
                request = newer;
            }
            let image = self.render(request)?;
            (self.report)(Update::Page { request, image });
        }
        Ok(())
    }

    fn render(&self, request: RenderRequest) -> Result<RgbaImage, Problem> {
        channel::send(&self.channel, request)?;
        match channel::receive(&self.channel, self.limits.render)? {
            WorkerEvent::Page { index, image }
                if index == request.page && image.dimensions().fits_within(request.bounds) =>
            {
                Ok(image)
            }
            other => Err(unexpected(&other)),
        }
    }
}

fn unexpected(event: &WorkerEvent) -> Problem {
    match event {
        WorkerEvent::Failed(code) => Problem::Reported(*code),
        _ => Problem::BrokeProtocol,
    }
}

/// Opens a regular file without reading it. Checking first avoids blocking on a
/// named pipe, and checking again avoids trusting a path that changed.
fn open_document(path: &Path) -> Option<File> {
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

/// Starts the worker with nothing from this process but the two descriptors.
/// `command` is dropped on return, which closes our copy of `worker_end`.
fn start(mut command: Command, document: File, worker_end: UnixStream) -> Result<Running, Problem> {
    command
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::from(document))
        .stdout(Stdio::from(OwnedFd::from(worker_end)))
        .stderr(Stdio::null())
        .spawn()
        .map(Running)
        .map_err(|_| Problem::NotStarted)
}
