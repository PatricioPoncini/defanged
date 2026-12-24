//! Platform sandboxes for the worker process.
//!
//! No backend is implemented yet, so [`activate`] always fails. Callers must
//! refuse to read any file when it does.

/// Reasons the sandbox could not be activated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SandboxError {
    /// This build has no sandbox backend for the current platform.
    #[error("no sandbox backend is available")]
    Unavailable,
}

/// Permanently restricts the current process.
///
/// # Errors
///
/// Returns an error if any part of the sandbox could not be activated. The
/// process may then be partially restricted, and must exit without reading
/// untrusted input.
pub fn activate() -> Result<(), SandboxError> {
    Err(SandboxError::Unavailable)
}
