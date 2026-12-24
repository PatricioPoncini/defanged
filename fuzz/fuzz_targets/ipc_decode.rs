//! Decoding must never crash, and accepted messages must have one encoding.
#![no_main]

use defanged_ipc::{RenderRequest, WorkerEvent};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut rest = data;
    let mut encoded = Vec::new();
    while let Ok(Some(event)) = WorkerEvent::read_from(&mut rest) {
        event.write_to(&mut encoded).unwrap();
        assert_eq!(encoded, data[..data.len() - rest.len()]);
    }

    let mut rest = data;
    if let Ok(Some(request)) = RenderRequest::read_from(&mut rest) {
        let mut encoded = Vec::new();
        request.write_to(&mut encoded).unwrap();
        assert_eq!(encoded, data[..data.len() - rest.len()]);
    }
});
