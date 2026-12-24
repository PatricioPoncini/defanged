//! Defanged desktop application.
//!
//! The UI never interprets a document. It passes the path to the supervisor and
//! only displays pixels that were already validated.
#![forbid(unsafe_code)]

mod dialog;
mod layout;
mod text;
mod viewer;

use std::path::PathBuf;
use std::process::{Command, ExitCode};

use eframe::egui;

use viewer::Viewer;

const WORKER_NAME: &str = "defanged-worker";

fn main() -> ExitCode {
    let Some(worker) = worker_path() else {
        eprintln!("Defanged could not find its worker program. Reinstall the application.");
        return ExitCode::FAILURE;
    };
    let document = std::env::args_os().nth(1).map(PathBuf::from);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("defanged")
            .with_inner_size([900.0, 1000.0])
            .with_min_inner_size([480.0, 320.0]),
        ..Default::default()
    };
    let result = eframe::run_native(
        "Defanged",
        options,
        Box::new(move |creation| {
            let mut viewer = Viewer::new(&creation.egui_ctx, move || Command::new(&worker));
            if let Some(path) = document {
                viewer.open(&creation.egui_ctx, path);
            }
            Ok(Box::new(viewer))
        }),
    );
    if result.is_ok() {
        ExitCode::SUCCESS
    } else {
        eprintln!("Defanged could not open a window.");
        ExitCode::FAILURE
    }
}

/// The worker is installed next to this program. No other location is tried, so
/// that nothing in the environment can replace it.
fn worker_path() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?.canonicalize().ok()?;
    let worker = program.with_file_name(WORKER_NAME);
    worker.is_file().then_some(worker)
}
