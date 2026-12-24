//! Bounded message protocol between the Defanged UI and its worker.
//!
//! The UI treats the worker as hostile, so decoding is strict:
//!
//! - Each message is a one-byte tag followed by fixed-size little-endian
//!   fields. Only a rendered page has variable-size data, and its size is
//!   derived from the validated dimensions, never from a separate length.
//! - Limits are checked before any pixel memory is allocated, and that memory
//!   grows with the data received, not with the size the peer claims.
//! - Every message has exactly one valid encoding.
//! - Errors carry fixed codes, never text supplied by the peer.
//!
//! Reads block, so callers are responsible for enforcing timeouts.
#![forbid(unsafe_code)]

mod message;
mod types;

pub use message::{DecodeError, RenderRequest, WorkerEvent};
pub use types::{
    Dimensions, FailureCode, InvalidValue, MAX_PAGES, MAX_PIXELS, MAX_SIDE, PageCount, PageIndex,
    RgbaImage,
};
