//! Opening and rendering any file must neither corrupt memory nor hang.
//!
//! This runs the code of the worker without its sandbox. Only use it with public
//! test files, never with real malware.
#![no_main]

#[path = "../../crates/defanged-worker/src/document.rs"]
mod document;
#[path = "../../crates/defanged-worker/src/pdf.rs"]
mod pdf;
#[path = "../../crates/defanged-worker/src/picture.rs"]
mod picture;

use defanged_ipc::{Dimensions, PageIndex};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(document) = document::Document::open(data.to_vec()) else {
        return;
    };
    if document.page_count().is_ok() {
        let bounds = Dimensions::new(200, 200).unwrap();
        if let Ok(image) = document.render(PageIndex::new(0).unwrap(), bounds) {
            assert!(image.dimensions().fits_within(bounds));
        }
    }
});
