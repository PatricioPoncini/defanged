//! Linux sandbox: Landlock and seccomp.

use std::collections::BTreeMap;

use landlock::{
    ABI, Access, AccessFs, AccessNet, CompatLevel, Compatible, Ruleset, RulesetAttr,
    RulesetCreated, RulesetError, RulesetStatus, Scope,
};
use seccompiler::{
    BackendError, BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition,
    SeccompFilter, SeccompRule,
};

use crate::SandboxError;

/// Supported Landlock versions, newest first. The last one is the minimum.
const LANDLOCK_VERSIONS: [ABI; 7] = [
    ABI::V10,
    ABI::V9,
    ABI::V8,
    ABI::V7,
    ABI::V6,
    ABI::V5,
    ABI::V4,
];

/// System calls allowed with any argument. Every other call kills the process.
/// Adding one requires a reason here and a test.
const ALLOWED: &[libc::c_long] = &[
    // Use the descriptors that are already open.
    libc::SYS_read,
    libc::SYS_write,
    // Manage memory. `mmap` and `mprotect` are restricted separately.
    libc::SYS_brk,
    libc::SYS_munmap,
    libc::SYS_mremap,
    // Seed hash maps.
    libc::SYS_getrandom,
    // Exit.
    libc::SYS_exit_group,
];

/// System calls allowed only without `PROT_EXEC`, which is in argument 2 of both.
const ALLOWED_WITHOUT_EXEC: [libc::c_long; 2] = [libc::SYS_mmap, libc::SYS_mprotect];

#[expect(unsafe_code, reason = "close_range has no safe wrapper")]
pub(crate) fn close_descriptors() -> Result<(), SandboxError> {
    // SAFETY: takes plain integers and touches no memory. `prepare` documents
    // that descriptors owned by Rust values are closed too.
    let status = unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) };
    if status == 0 {
        Ok(())
    } else {
        Err(SandboxError::Descriptors)
    }
}

/// The limit covers the whole address space, which starts almost empty.
#[expect(
    clippy::unnecessary_wraps,
    reason = "it can fail on other platforms, which share this interface"
)]
pub(crate) fn address_space() -> Result<u64, SandboxError> {
    Ok(0)
}

pub(crate) fn activate() -> Result<(), SandboxError> {
    // Both mechanisms only restrict the calling thread and its future children.
    let threads = std::fs::read_dir("/proc/self/task")
        .map_err(|_| SandboxError::MultipleThreads)?
        .count();
    if threads != 1 {
        return Err(SandboxError::MultipleThreads);
    }
    disable_dumping()?;
    enforce_landlock()?;
    enforce_seccomp()
}

/// Stops the kernel from dumping this process, even to a crash handler that
/// ignores the core size limit, and from letting others trace it.
#[expect(unsafe_code, reason = "prctl has no safe wrapper")]
fn disable_dumping() -> Result<(), SandboxError> {
    let zero: libc::c_ulong = 0;
    // SAFETY: PR_SET_DUMPABLE takes plain integers and touches no memory.
    let status = unsafe { libc::prctl(libc::PR_SET_DUMPABLE, zero, zero, zero, zero) };
    if status == 0 {
        Ok(())
    } else {
        Err(SandboxError::CoreDumps)
    }
}

/// Denies every access right the kernel knows, with no exceptions.
fn enforce_landlock() -> Result<(), SandboxError> {
    let ruleset = LANDLOCK_VERSIONS
        .into_iter()
        .find_map(|abi| create_ruleset(abi).ok())
        .ok_or(SandboxError::Landlock)?;
    let status = ruleset
        .restrict_self()
        .map_err(|_| SandboxError::Landlock)?;
    if status.ruleset == RulesetStatus::FullyEnforced && status.no_new_privs {
        Ok(())
    } else {
        Err(SandboxError::Landlock)
    }
}

/// Fails if the kernel does not support everything in `abi`.
fn create_ruleset(abi: ABI) -> Result<RulesetCreated, RulesetError> {
    let mut ruleset = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(abi))?
        .handle_access(AccessNet::from_all(abi))?;
    let scopes = Scope::from_all(abi);
    if !scopes.is_empty() {
        ruleset = ruleset.scope(scopes)?;
    }
    ruleset.create()
}

fn enforce_seccomp() -> Result<(), SandboxError> {
    let program = build_filter().map_err(|_| SandboxError::Seccomp)?;
    seccompiler::apply_filter(&program).map_err(|_| SandboxError::Seccomp)
}

fn build_filter() -> Result<BpfProgram, BackendError> {
    let exec = u64::from(libc::PROT_EXEC.unsigned_abs());
    let mut rules: BTreeMap<i64, Vec<SeccompRule>> =
        ALLOWED.iter().map(|&call| (call, Vec::new())).collect();
    for call in ALLOWED_WITHOUT_EXEC {
        let not_executable =
            SeccompCondition::new(2, SeccompCmpArgLen::Dword, SeccompCmpOp::MaskedEq(exec), 0)?;
        rules.insert(call, vec![SeccompRule::new(vec![not_executable])?]);
    }
    SeccompFilter::new(
        rules,
        SeccompAction::KillProcess,
        SeccompAction::Allow,
        std::env::consts::ARCH.try_into()?,
    )?
    .try_into()
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind;
    use std::net::{TcpListener, TcpStream};

    use super::*;

    /// seccomp hides Landlock in the full sandbox, so check that Landlock works
    /// on its own. It only affects the thread that enables it.
    #[test]
    fn landlock_denies_files_and_tcp_by_itself() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let program = std::env::current_exe().unwrap();
        std::fs::File::open(&program).unwrap();
        TcpStream::connect(address).unwrap();

        std::thread::spawn(move || {
            enforce_landlock().unwrap();
            let file = std::fs::File::open(&program).unwrap_err();
            assert_eq!(file.kind(), ErrorKind::PermissionDenied);
            let tcp = TcpStream::connect(address).unwrap_err();
            assert_eq!(tcp.kind(), ErrorKind::PermissionDenied);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn refuses_to_activate_with_other_threads() {
        // The test harness already runs this in a second thread.
        assert_eq!(activate(), Err(SandboxError::MultipleThreads));
    }
}
