//! Restrictions shared by all platforms.

use crate::SandboxError;

/// Sets the core dump size limit to zero, permanently for this process.
#[expect(unsafe_code, reason = "setrlimit has no safe wrapper")]
pub(crate) fn disable_core_dumps() -> Result<(), SandboxError> {
    let limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid `rlimit` that outlives the call, which only
    // reads it.
    let status = unsafe { libc::setrlimit(libc::RLIMIT_CORE, &raw const limit) };
    if status == 0 {
        Ok(())
    } else {
        Err(SandboxError::CoreDumps)
    }
}
