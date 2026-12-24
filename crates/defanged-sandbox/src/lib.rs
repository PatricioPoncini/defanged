//! Platform sandboxes for the worker process.
//!
//! After activation the process can compute, allocate memory up to
//! [`MEMORY_LIMIT`], and use standard input, output and error. It cannot open files by path, use the network,
//! start processes or signal others. Restrictions are permanent.
//!
//! - **Linux:** Landlock restricts files and TCP. seccomp allows a short list of
//!   system calls and kills the process on any other.
//! - **macOS:** a Seatbelt profile denies everything by default. Forbidden
//!   operations fail with an error instead of killing the process.

mod process;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("Defanged has no sandbox for this platform");

/// Memory that the process may add after activation, in bytes. On Linux it also
/// covers what the process already uses, which is a few megabytes.
///
/// Enough for every file in the test corpus at normal size. Two of them need more
/// at the largest zoom, up to 4 GiB, which would put small computers at risk.
pub const MEMORY_LIMIT: usize = 2 * 1024 * 1024 * 1024;

/// Why the sandbox could not be activated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SandboxError {
    /// Inherited file descriptors could not be closed.
    #[error("could not close inherited file descriptors")]
    Descriptors,
    /// Core dumps, which could write document content to disk, stayed enabled.
    #[error("could not disable core dumps")]
    CoreDumps,
    /// The memory limit could not be set or is not being enforced.
    #[error("could not limit memory")]
    MemoryLimit,
    /// Another thread exists, and it could escape the sandbox.
    #[error("the process must have a single thread")]
    MultipleThreads,
    /// Landlock is missing, too old or could not be fully enforced.
    #[error("Landlock could not be fully enforced")]
    Landlock,
    /// The system call filter could not be installed.
    #[error("the seccomp filter could not be installed")]
    Seccomp,
    /// The Seatbelt profile could not be applied or is not being enforced.
    #[error("the Seatbelt profile could not be enforced")]
    Seatbelt,
}

/// A process that is ready to enter the sandbox but is not restricted yet.
#[derive(Debug)]
#[must_use = "the process is not sandboxed until `activate` succeeds"]
pub struct Prepared(());

/// Closes every file descriptor except standard input, output and error, so the
/// sandbox cannot be bypassed through a file the parent left open.
///
/// Call this first in `main`. Any other descriptor already in use is closed too,
/// even if a Rust value still owns it.
///
/// # Errors
///
/// Returns [`SandboxError::Descriptors`] if they could not be closed. The
/// process must exit.
pub fn prepare() -> Result<Prepared, SandboxError> {
    platform::close_descriptors()?;
    Ok(Prepared(()))
}

impl Prepared {
    /// Permanently restricts the process. Call it before reading any untrusted
    /// byte and before starting any thread.
    ///
    /// # Errors
    ///
    /// Returns an error if any part of the sandbox could not be activated. The
    /// process may be partially restricted, and must exit without reading
    /// untrusted input.
    pub fn activate(self) -> Result<(), SandboxError> {
        process::disable_core_dumps()?;
        process::limit_memory(platform::address_space()?)?;
        platform::activate()
    }
}
