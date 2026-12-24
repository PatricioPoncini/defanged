//! Native dialog to choose a file, without blocking the UI.

use std::future::Future;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::Thread;

use eframe::egui;

/// A dialog that is open.
pub(crate) struct FileDialog(Receiver<Option<PathBuf>>);

impl FileDialog {
    /// Must be called from the main thread, as macOS requires.
    pub(crate) fn open(ctx: &egui::Context) -> Option<Self> {
        let choice = rfd::AsyncFileDialog::new()
            .add_filter(
                "PDFs and images",
                &["pdf", "png", "jpg", "jpeg", "gif", "webp"],
            )
            .add_filter("All files", &["*"])
            .pick_file();
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("file-dialog".into())
            .spawn(move || {
                let path = block_on(choice).map(|file| file.path().to_path_buf());
                // The window may be closed, and then nobody needs the answer.
                let _ = sender.send(path);
                ctx.request_repaint();
            })
            .ok()?;
        Some(Self(receiver))
    }

    /// Returns `None` while the dialog is open, then the chosen file, if any.
    pub(crate) fn poll(&self) -> Option<Option<PathBuf>> {
        match self.0.try_recv() {
            Ok(choice) => Some(choice),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(None),
        }
    }
}

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Waits for a future on this thread.
fn block_on<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => std::thread::park(),
        }
    }
}
