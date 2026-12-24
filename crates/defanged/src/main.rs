//! Defanged desktop application. The UI is not implemented yet.
#![forbid(unsafe_code)]

use std::process::ExitCode;

fn main() -> ExitCode {
    eprintln!("Defanged is in early development and cannot open files yet.");
    ExitCode::FAILURE
}
