//! Runs the real worker, sandbox included, as the UI will.

use std::fs::File;
use std::io::{Read, Seek, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use defanged_ipc::{Dimensions, PageIndex, RenderRequest, RgbaImage, WorkerEvent};

pub const WORKER: &str = env!("CARGO_BIN_EXE_defanged-worker");

pub struct Worker {
    child: Child,
    channel: UnixStream,
    document: File,
}

impl Worker {
    /// Starts `command`, which must run the worker, on a document.
    pub fn start(command: Command, data: &[u8]) -> Self {
        let mut document = unnamed_file();
        document.write_all(data).unwrap();
        document.rewind().unwrap();
        Self::start_with_file(command, document)
    }

    pub fn start_with_file(mut command: Command, document: File) -> Self {
        let (channel, theirs) = UnixStream::pair().unwrap();
        channel
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let child = command
            .env_clear()
            .stdin(Stdio::from(document.try_clone().unwrap()))
            .stdout(Stdio::from(OwnedFd::from(theirs)))
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Self {
            child,
            channel,
            document,
        }
    }

    /// Returns the next event, or `None` if the worker closed the channel.
    pub fn event(&mut self) -> Option<WorkerEvent> {
        WorkerEvent::read_from(&mut self.channel).unwrap()
    }

    pub fn request(&mut self, page: u32, width: u32, height: u32) {
        RenderRequest {
            page: PageIndex::new(page).unwrap(),
            bounds: Dimensions::new(width, height).unwrap(),
        }
        .write_to(&mut self.channel)
        .unwrap();
    }

    pub fn render(&mut self, width: u32, height: u32) -> RgbaImage {
        self.render_page(0, width, height)
    }

    pub fn render_page(&mut self, page: u32, width: u32, height: u32) -> RgbaImage {
        self.request(page, width, height);
        match self.event() {
            Some(WorkerEvent::Page { index, image }) if index.get() == page => image,
            other => panic!("expected a page, got {other:?}"),
        }
    }

    /// Closes the channel, as the UI does, and waits for the worker to exit.
    /// Also returns how many bytes of the document were read.
    pub fn finish(mut self) -> (ExitStatus, u64) {
        // This fails on macOS if the worker has already closed its side.
        let _ = self.channel.shutdown(std::net::Shutdown::Write);
        let mut rest = Vec::new();
        self.channel.read_to_end(&mut rest).unwrap();
        assert!(rest.is_empty(), "unexpected data after the last event");
        let status = self.child.wait().unwrap();
        // The descriptor shares its offset with the worker.
        (status, self.document.stream_position().unwrap())
    }
}

/// Creates an empty file that no path refers to.
pub fn unnamed_file() -> File {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let name = format!(
        "defanged-document-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let path = std::env::temp_dir().join(name);
    let file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    file
}
