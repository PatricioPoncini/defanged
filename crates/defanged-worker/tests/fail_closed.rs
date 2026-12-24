//! Without an active sandbox, the worker must refuse to work.

use std::io::{Seek, Write};
use std::process::{Command, Stdio};

use defanged_ipc::{FailureCode, WorkerEvent};

#[test]
fn refuses_to_read_the_document_without_a_sandbox() {
    let path = std::env::temp_dir().join(format!("defanged-decoy-{}", std::process::id()));
    let mut document = std::fs::File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    document.write_all(b"decoy").unwrap();
    document.rewind().unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_defanged-worker"))
        .stdin(Stdio::from(document.try_clone().unwrap()))
        .output()
        .unwrap();

    assert!(!output.status.success());
    let mut events = output.stdout.as_slice();
    assert_eq!(
        WorkerEvent::read_from(&mut events).unwrap(),
        Some(WorkerEvent::Failed(FailureCode::SandboxUnavailable))
    );
    assert_eq!(WorkerEvent::read_from(&mut events).unwrap(), None);
    // The descriptor shares its offset with the worker, so any read would move it.
    assert_eq!(document.stream_position().unwrap(), 0);
}
