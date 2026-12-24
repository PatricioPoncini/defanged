//! macOS sandbox: a Seatbelt profile that denies everything.

use std::ffi::{CStr, c_char, c_int};

use crate::SandboxError;

/// Every operation is denied, with no exceptions. Descriptors that are already
/// open keep working. Adding a rule requires a reason here and a test.
const PROFILE: &CStr = c"(version 1)\n(deny default)\n";

#[expect(unsafe_code, reason = "Seatbelt is only available as a C API")]
// SAFETY: these match the declarations used by Chromium's seatbelt.cc. Both are
// exported by libSystem, which is always linked.
unsafe extern "C" {
    fn sandbox_init_with_parameters(
        profile: *const c_char,
        flags: u64,
        parameters: *const *const c_char,
        error: *mut *mut c_char,
    ) -> c_int;
    fn sandbox_free_error(error: *mut c_char);
}

#[expect(unsafe_code, reason = "close has no safe wrapper for raw descriptors")]
pub(crate) fn close_descriptors() -> Result<(), SandboxError> {
    for descriptor in extra_descriptors()? {
        // SAFETY: takes a plain integer and touches no memory. `prepare`
        // documents that descriptors owned by Rust values are closed too. The
        // result is ignored because the list includes the one used to read
        // /dev/fd, which is already closed. The check below covers the rest.
        unsafe { libc::close(descriptor) };
    }
    // Reading /dev/fd opens one descriptor, so exactly one may remain.
    if extra_descriptors()?.len() <= 1 {
        Ok(())
    } else {
        Err(SandboxError::Descriptors)
    }
}

/// Lists open descriptors other than standard input, output and error.
fn extra_descriptors() -> Result<Vec<c_int>, SandboxError> {
    let mut descriptors = Vec::new();
    for entry in std::fs::read_dir("/dev/fd").map_err(|_| SandboxError::Descriptors)? {
        let descriptor = entry
            .ok()
            .and_then(|entry| entry.file_name().to_str()?.parse::<c_int>().ok())
            .ok_or(SandboxError::Descriptors)?;
        if descriptor > libc::STDERR_FILENO {
            descriptors.push(descriptor);
        }
    }
    Ok(descriptors)
}

/// Returns the address space in use. It has hundreds of gigabytes that the system
/// reserves in every process, so the memory limit must start from there.
#[expect(unsafe_code, reason = "proc_pidinfo has no safe wrapper")]
pub(crate) fn address_space() -> Result<u64, SandboxError> {
    let process = c_int::try_from(std::process::id()).map_err(|_| SandboxError::MemoryLimit)?;
    let size =
        c_int::try_from(size_of::<libc::proc_taskinfo>()).map_err(|_| SandboxError::MemoryLimit)?;
    let mut info = std::mem::MaybeUninit::<libc::proc_taskinfo>::zeroed();
    // SAFETY: `info` is writable and has the size passed.
    let written = unsafe {
        libc::proc_pidinfo(
            process,
            libc::PROC_PIDTASKINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if written != size {
        return Err(SandboxError::MemoryLimit);
    }
    // SAFETY: the structure only has integers, so any content is valid.
    Ok(unsafe { info.assume_init() }.pti_virtual_size)
}

pub(crate) fn activate() -> Result<(), SandboxError> {
    apply_profile()?;
    // The API is undocumented, so confirm that it had an effect.
    match std::fs::File::open("/") {
        Err(error) if error.raw_os_error() == Some(libc::EPERM) => Ok(()),
        _ => Err(SandboxError::Seatbelt),
    }
}

#[expect(unsafe_code, reason = "Seatbelt is only available as a C API")]
fn apply_profile() -> Result<(), SandboxError> {
    let parameters = [std::ptr::null::<c_char>()];
    let mut error = std::ptr::null_mut();
    // SAFETY: `PROFILE` is NUL-terminated, `parameters` is a NULL-terminated
    // list, `error` is a valid place to store a pointer, and all outlive the
    // call.
    let status = unsafe {
        sandbox_init_with_parameters(PROFILE.as_ptr(), 0, parameters.as_ptr(), &raw mut error)
    };
    if !error.is_null() {
        // SAFETY: a non-null `error` was allocated by the call above and is
        // released exactly once.
        unsafe { sandbox_free_error(error) };
    }
    if status == 0 {
        Ok(())
    } else {
        Err(SandboxError::Seatbelt)
    }
}
