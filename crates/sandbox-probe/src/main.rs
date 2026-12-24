//! Test program that attempts one operation, with or without the sandbox.
//!
//! Usage: `sandbox-probe <control|sandboxed> <operation> [argument]`
//!
//! Never shipped. The isolation tests run it once per operation, because on
//! Linux the first forbidden system call kills the process.
#![expect(
    unsafe_code,
    reason = "attempts system calls that have no safe wrapper"
)]

use std::fs::{File, OpenOptions};
use std::io::{Error, Read, Result, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::os::fd::FromRawFd;
use std::os::unix::net::UnixStream;
use std::process::{Command, ExitCode};

/// Printed once the sandbox is active, before attempting the operation.
const ACTIVE: &str = "sandbox active\n";
const EXIT_DENIED: u8 = 10;
const EXIT_NOT_ACTIVATED: u8 = 20;
const EXIT_USAGE: u8 = 30;

fn main() -> ExitCode {
    let mut arguments = std::env::args().skip(1);
    let mode = arguments.next().unwrap_or_default();
    let operation = arguments.next().unwrap_or_default();
    let argument = arguments.next().unwrap_or_default();

    if mode == "sandboxed" {
        let active = defanged_sandbox::prepare().and_then(defanged_sandbox::Prepared::activate);
        if active.is_err() || print(ACTIVE).is_err() {
            return ExitCode::from(EXIT_NOT_ACTIVATED);
        }
    }
    match attempt(&operation, &argument) {
        None => ExitCode::from(EXIT_USAGE),
        Some(Ok(())) => ExitCode::SUCCESS,
        Some(Err(error)) => {
            // Printing may fail too. The exit code is what matters.
            let _ = print(&format!("errno {}\n", error.raw_os_error().unwrap_or(0)));
            ExitCode::from(EXIT_DENIED)
        }
    }
}

fn print(text: &str) -> Result<()> {
    let mut out = std::io::stdout().lock();
    out.write_all(text.as_bytes())?;
    out.flush()
}

/// Returns `None` if the operation is unknown.
fn attempt(operation: &str, argument: &str) -> Option<Result<()>> {
    Some(match operation {
        "read-stdin" => std::io::stdin().read_to_end(&mut Vec::new()).map(drop),
        "allocate" => {
            allocate();
            Ok(())
        }
        "allocate-4-gib" => allocate_4_gib(),
        "raise-memory-limit" => raise_memory_limit(),
        "read-file" => File::open(argument).map(drop),
        "write-file" => OpenOptions::new().append(true).open(argument).map(drop),
        "create-file" => File::create_new(argument).map(drop),
        "delete-file" => std::fs::remove_file(argument),
        "stat-file" => std::fs::metadata(argument).map(drop),
        "list-directory" => std::fs::read_dir(argument).map(drop),
        "read-descriptor-100" => read_descriptor_100(),
        "tcp-connect" => TcpStream::connect(argument).map(drop),
        "tcp-listen" => TcpListener::bind("127.0.0.1:0").map(drop),
        "udp-send" => UdpSocket::bind("127.0.0.1:0")
            .and_then(|socket| socket.send_to(b"x", argument))
            .map(drop),
        "unix-connect" => UnixStream::connect(argument).map(drop),
        "run-program" => Command::new("/usr/bin/true").status().map(drop),
        "fork" => fork(),
        "signal" => signal(argument),
        other => return platform::attempt(other),
    })
}

/// Uses memory in the ways a parser does, to cover every allowed system call.
fn allocate() {
    // One large block, then growing it in place.
    let mut large = vec![1u8; 256 * 1024 * 1024];
    large.reserve_exact(256 * 1024 * 1024);
    std::hint::black_box(&large);
    // Many small blocks, which grow the heap.
    let small: Vec<Box<[u8; 1024]>> = (0..4096).map(|_| Box::new([1; 1024])).collect();
    std::hint::black_box(&small);
    // A hash map, which needs random numbers.
    let map: std::collections::HashMap<u8, u8> = [(1, 1)].into();
    std::hint::black_box(&map);
}

/// Reserves 4 GiB in small blocks, without using them.
fn allocate_4_gib() -> Result<()> {
    let mut blocks = Vec::new();
    for _ in 0..256 {
        let mut block = Vec::<u8>::new();
        block
            .try_reserve_exact(16 * 1024 * 1024)
            .map_err(|_| Error::from_raw_os_error(libc::ENOMEM))?;
        blocks.push(block);
    }
    std::hint::black_box(&blocks);
    Ok(())
}

fn raise_memory_limit() -> Result<()> {
    let limit = libc::rlimit {
        rlim_cur: libc::RLIM_INFINITY,
        rlim_max: libc::RLIM_INFINITY,
    };
    // SAFETY: `limit` is valid and outlives the call, which only reads it.
    check(unsafe { libc::setrlimit(libc::RLIMIT_AS, &raw const limit) }.into())
}

fn check(status: libc::c_long) -> Result<()> {
    if status < 0 {
        Err(Error::last_os_error())
    } else {
        Ok(())
    }
}

fn read_descriptor_100() -> Result<()> {
    // SAFETY: nothing else in this process uses descriptor 100. If it is closed,
    // reading fails with an error. `ManuallyDrop` avoids closing it again.
    let file = std::mem::ManuallyDrop::new(unsafe { File::from_raw_fd(100) });
    (&*file).read(&mut [0; 1]).map(drop)
}

fn fork() -> Result<()> {
    // SAFETY: the child exits at once, without running any other code.
    let child = unsafe { libc::fork() };
    if child == 0 {
        // SAFETY: ends the child process.
        unsafe { libc::_exit(0) }
    }
    check(child.into())
}

fn signal(process: &str) -> Result<()> {
    let process = process.parse().map_err(Error::other)?;
    // SAFETY: takes plain integers. Signal 0 only checks for permission.
    check(unsafe { libc::kill(process, 0) }.into())
}

#[cfg(target_os = "linux")]
mod platform {
    use std::os::unix::net::UnixDatagram;

    use super::{Result, check};

    pub(super) fn attempt(operation: &str) -> Option<Result<()>> {
        Some(match operation {
            // Leak it, because closing it is forbidden too and would hide a gap.
            "create-socket" => UnixDatagram::unbound().map(std::mem::forget),
            "clone3" => clone3(),
            "io-uring" => io_uring(),
            "ptrace" => ptrace(),
            "map-executable" => map_executable(),
            "make-executable" => make_executable(),
            _ => return None,
        })
    }

    fn io_uring() -> Result<()> {
        let mut parameters = [0u64; 15];
        // SAFETY: the buffer is 120 bytes and aligned, as `io_uring_params` needs.
        check(unsafe { libc::syscall(libc::SYS_io_uring_setup, 1, parameters.as_mut_ptr()) })
    }

    /// `fork` uses the older `clone`, so try its replacement too.
    fn clone3() -> Result<()> {
        // `clone_args` version 0. Field 4 is the signal sent when the child exits.
        let mut arguments = [0u64; 8];
        arguments[4] = u64::from(libc::SIGCHLD.unsigned_abs());
        // SAFETY: the buffer has the size passed. Without CLONE_VM the child
        // gets its own copy of memory, like `fork`, and exits at once.
        let child = unsafe {
            libc::syscall(
                libc::SYS_clone3,
                arguments.as_mut_ptr(),
                size_of_val(&arguments),
            )
        };
        if child == 0 {
            // SAFETY: ends the child process.
            unsafe { libc::_exit(0) }
        }
        check(child)
    }

    fn ptrace() -> Result<()> {
        // SAFETY: PTRACE_TRACEME ignores its other arguments.
        check(unsafe { libc::ptrace(libc::PTRACE_TRACEME, 0, 0, 0) })
    }

    fn map(protection: libc::c_int) -> Result<*mut libc::c_void> {
        // SAFETY: creates a new private mapping, which nothing else refers to.
        let address = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                4096,
                protection,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if address == libc::MAP_FAILED {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(address)
        }
    }

    fn map_executable() -> Result<()> {
        map(libc::PROT_READ | libc::PROT_EXEC).map(drop)
    }

    fn make_executable() -> Result<()> {
        let address = map(libc::PROT_READ | libc::PROT_WRITE)?;
        // SAFETY: `address` is a mapping of this size that nothing else uses.
        check(unsafe { libc::mprotect(address, 4096, libc::PROT_READ | libc::PROT_EXEC) }.into())
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::{c_char, c_int, c_uint};

    use super::Result;

    // SAFETY: matches <servers/bootstrap.h>. Exported by libSystem.
    unsafe extern "C" {
        static bootstrap_port: c_uint;
        fn bootstrap_look_up(port: c_uint, name: *const c_char, service: *mut c_uint) -> c_int;
    }

    pub(super) fn attempt(operation: &str) -> Option<Result<()>> {
        match operation {
            "pasteboard-service" => Some(look_up_pasteboard()),
            _ => None,
        }
    }

    /// Contacting system services is how a process reaches the clipboard,
    /// keychain and others.
    fn look_up_pasteboard() -> Result<()> {
        let mut service = 0;
        // SAFETY: the name is NUL-terminated and `service` is a valid place to
        // store the port. `bootstrap_port` is set before `main`.
        let status = unsafe {
            bootstrap_look_up(
                bootstrap_port,
                c"com.apple.pasteboard.1".as_ptr(),
                &raw mut service,
            )
        };
        if status == 0 {
            Ok(())
        } else {
            Err(std::io::Error::from_raw_os_error(status))
        }
    }
}
