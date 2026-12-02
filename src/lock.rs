//! The daemon's single-instance lock: an flock held for the daemon's
//! life. The kernel is the whole truth — a lock present means the daemon
//! is alive, a lock absent means it is gone, and `stop` is done only
//! once the lock is really released (it refuses to lie on the daemon's
//! behalf by reporting a kill it didn't see land).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;

/// Acquire the lock, or None when another daemon holds it. The guard is
/// the File: dropped, the flock goes. An unopenable lock file is a hard
/// error (the caller cannot run at all), told apart from a held one.
pub enum Acquire {
    Held(File),
    Busy,
    CantOpen(String),
}

pub fn acquire(state: &Path) -> Acquire {
    let mut f = match OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(state.join("daemon.lock"))
    {
        Ok(f) => f,
        Err(e) => return Acquire::CantOpen(e.to_string()),
    };
    if flock_exclusive(&f) {
        let _ = writeln!(f, "{}", std::process::id());
        Acquire::Held(f)
    } else {
        Acquire::Busy
    }
}

/// The daemon is running iff the lock is held. A lock file nobody holds
/// reads as not running (the flock died with its process even when the
/// file stayed).
pub fn is_running(state: &Path) -> bool {
    match OpenOptions::new()
        .read(true)
        .open(state.join("daemon.lock"))
    {
        Ok(f) => flock_is_held(&f),
        Err(_) => false,
    }
}

/// The pid the lock names, if it reads.
pub fn read_pid(state: &Path) -> Option<u32> {
    let s = std::fs::read_to_string(state.join("daemon.lock")).ok()?;
    s.trim().parse().ok()
}

/// `stop`: TERM the pid the lock names, wait for the flock to really be
/// gone, and report it. The lock is the verdict, not the kill's return.
pub fn stop_cli(state: &Path) -> std::process::ExitCode {
    if !is_running(state) {
        println!("magpie-status daemon not running");
        return std::process::ExitCode::SUCCESS;
    }
    let pid = read_pid(state);
    if let Some(pid) = pid {
        // TERM only; the daemon's loop exits between reads, and the
        // kernel takes the flock with it
        let _ = nix_kill(pid);
    }
    // wait up to 10 s for the release; poll twice a second
    for _ in 0..20 {
        if !is_running(state) {
            println!("magpie-status daemon stopped");
            return std::process::ExitCode::SUCCESS;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    eprintln!(
        "magpie-status daemon pid={:?} did not release its lock in 10 s",
        pid
    );
    std::process::ExitCode::FAILURE
}

// flock(2) and kill(2) through the libc of the day: three small raw
// calls, not a crate for them (std has neither).
unsafe extern "C" {
    fn flock(fd: i32, op: i32) -> i32;
    fn kill(pid: u32, sig: i32) -> i32;
}

const LOCK_EX: i32 = 2;
const LOCK_NB: i32 = 4;

/// Exclusive, non-blocking; true once taken.
fn flock_exclusive(f: &File) -> bool {
    unsafe { flock(fd_of(f), LOCK_EX | LOCK_NB) == 0 }
}

/// Held by a live process? The probe: try to take it — a takeover means
/// nobody holds it, EWOULDBLOCK means one does. Taking it here is safe:
/// our fd's release on drop can't disturb another daemon's later
/// acquire (the lock is per-fd, and we never keep it).
fn flock_is_held(f: &File) -> bool {
    unsafe { flock(fd_of(f), LOCK_EX | LOCK_NB) != 0 }
}

fn nix_kill(pid: u32) -> bool {
    unsafe { kill(pid, 15) == 0 }
}

#[cfg(unix)]
fn fd_of(f: &File) -> i32 {
    use std::os::fd::AsRawFd;
    f.as_raw_fd()
}
