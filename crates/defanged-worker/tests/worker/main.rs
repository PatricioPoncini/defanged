//! Tests of the real worker process.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    reason = "a panic in a test is a failure, and helpers fall outside clippy's test detection"
)]

mod activation;
mod common;
mod pdfs;
mod pictures;
mod supervised;
