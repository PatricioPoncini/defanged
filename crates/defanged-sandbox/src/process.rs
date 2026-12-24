//! Restrictions shared by all platforms.

use crate::{MEMORY_LIMIT, SandboxError};

/// Sets the core dump size limit to zero, permanently for this process.
pub(crate) fn disable_core_dumps() -> Result<(), SandboxError> {
    set_limit(libc::RLIMIT_CORE, 0).ok_or(SandboxError::CoreDumps)
}

/// Lets the process add at most [`MEMORY_LIMIT`] bytes to the `used` bytes of
/// address space, permanently. Further allocations fail, which ends the worker.
pub(crate) fn limit_memory(used: u64) -> Result<(), SandboxError> {
    u64::try_from(MEMORY_LIMIT)
        .ok()
        .and_then(|limit| used.checked_add(limit))
        .and_then(|limit| set_limit(libc::RLIMIT_AS, limit))
        .ok_or(SandboxError::MemoryLimit)?;
    // macOS does not document how it applies this limit, so confirm that it had
    // an effect. Reserving memory without using it costs nothing.
    match Vec::<u8>::new().try_reserve_exact(MEMORY_LIMIT.saturating_mul(2)) {
        Err(_) => Ok(()),
        Ok(()) => Err(SandboxError::MemoryLimit),
    }
}

/// The type of a resource name, which differs between systems.
#[cfg(target_os = "linux")]
type Resource = libc::__rlimit_resource_t;
#[cfg(target_os = "macos")]
type Resource = libc::c_int;

/// Sets a resource limit that the process cannot raise again.
#[expect(unsafe_code, reason = "setrlimit has no safe wrapper")]
fn set_limit(resource: Resource, value: u64) -> Option<()> {
    let limit = libc::rlimit {
        rlim_cur: value,
        rlim_max: value,
    };
    // SAFETY: `limit` is a valid `rlimit` that outlives the call, which only
    // reads it.
    let status = unsafe { libc::setrlimit(resource, &raw const limit) };
    (status == 0).then_some(())
}
