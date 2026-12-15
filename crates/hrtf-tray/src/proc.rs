// SPDX-License-Identifier: MIT
//! Process, lock and signal plumbing. Nothing here touches D-Bus or the display.

use std::io::Read;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub struct Captured {
    pub exit: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Run a program to completion with a timeout; kill it on timeout. Err = could not start, or timed out.
pub fn run_capture(program: &Path, args: &[&str], timeout: Duration) -> Result<Captured, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run {}: {e}", program.display()))?;
    fn reader<R: Read + Send + 'static>(r: Option<R>) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let mut s = Vec::new();
            if let Some(mut r) = r {
                let _ = r.by_ref().take(1 << 20).read_to_end(&mut s);
            }
            String::from_utf8_lossy(&s).into_owned()
        })
    }
    let (o, e) = (reader(child.stdout.take()), reader(child.stderr.take()));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {}
            Err(e) => return Err(format!("waiting for {}: {e}", program.display())),
        }
        if start.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "{} timed out after {} s",
                program.display(),
                timeout.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    Ok(Captured {
        exit: status.code(),
        stdout: o.join().unwrap_or_default(),
        stderr: e.join().unwrap_or_default(),
    })
}

/// True when `name` is an executable file somewhere on `path_var`.
pub fn on_path(name: &str, path_var: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path_var.split(':').filter(|s| !s.is_empty()).any(|d| {
        std::fs::metadata(Path::new(d).join(name))
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

/// Spawn a detached GUI/terminal program; a thread reaps it and logs a non-zero exit.
pub fn spawn_detached(argv: &[String]) -> Result<(), String> {
    let (prog, rest) = argv.split_first().ok_or("empty command")?;
    let mut child = Command::new(prog)
        .args(rest)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run {prog}: {e}"))?;
    let name = prog.clone();
    std::thread::spawn(move || match child.wait() {
        Ok(st) if !st.success() => eprintln!("hrtf-tray: {name} exited with {st}"),
        Ok(_) => {}
        Err(e) => eprintln!("hrtf-tray: waiting for {name}: {e}"),
    });
    Ok(())
}

// ------------------------------------------------------------------ single instance

pub enum Lock {
    Held(std::fs::File),
    /// Another tray owns the lock.
    Taken,
}

pub fn lock_path(runtime_dir: Option<&str>, uid: u32) -> PathBuf {
    match runtime_dir {
        Some(d) if d.starts_with('/') => Path::new(d).join("hrtf-linux-tray.lock"),
        _ => PathBuf::from(format!("/tmp/hrtf-linux-tray-{uid}.lock")),
    }
}

/// Take an exclusive non-blocking flock; the lock lives as long as the returned file (process lifetime).
pub fn acquire_lock(path: &Path) -> Result<Lock, String> {
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .map_err(|e| format!("cannot open lock file {}: {e}", path.display()))?;
    // SAFETY: flock on a valid, owned fd.
    let rc = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        return Ok(Lock::Held(f));
    }
    let e = std::io::Error::last_os_error();
    if e.raw_os_error() == Some(libc::EWOULDBLOCK) {
        Ok(Lock::Taken)
    } else {
        Err(format!("flock {}: {e}", path.display()))
    }
}

// ------------------------------------------------------------------ signals

pub static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst); // async-signal-safe
}

pub fn install_signal_handlers() -> Result<(), String> {
    for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: zeroed sigaction with a plain handler that only stores to an atomic.
        let rc = unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as usize;
            libc::sigemptyset(&mut sa.sa_mask);
            libc::sigaction(sig, &sa, std::ptr::null_mut())
        };
        if rc != 0 {
            return Err(format!(
                "sigaction({sig}): {}",
                std::io::Error::last_os_error()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_stdout_stderr_and_exit() {
        let r = run_capture(
            Path::new("/bin/sh"),
            &["-c", "echo out; echo err >&2; exit 3"],
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(
            (r.exit, r.stdout.trim(), r.stderr.trim()),
            (Some(3), "out", "err")
        );
    }

    #[test]
    fn capture_missing_program_is_error() {
        let e = run_capture(
            Path::new("/nonexistent/hrtfctl"),
            &[],
            Duration::from_secs(1),
        )
        .err()
        .unwrap();
        assert!(e.contains("cannot run"));
    }

    #[test]
    fn capture_timeout_kills() {
        let t = Instant::now();
        let e = run_capture(
            Path::new("/bin/sh"),
            &["-c", "sleep 30"],
            Duration::from_millis(200),
        )
        .err()
        .unwrap();
        assert!(e.contains("timed out"));
        assert!(t.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn path_lookup() {
        assert!(on_path("sh", "/nonexistent:/bin:/usr/bin"));
        assert!(!on_path("definitely-not-a-program-xyz", "/bin:/usr/bin"));
        assert!(!on_path("sh", ""));
    }

    #[test]
    fn lock_path_choice() {
        assert_eq!(
            lock_path(Some("/run/user/1000"), 1000),
            PathBuf::from("/run/user/1000/hrtf-linux-tray.lock")
        );
        assert_eq!(
            lock_path(None, 7),
            PathBuf::from("/tmp/hrtf-linux-tray-7.lock")
        );
        assert_eq!(
            lock_path(Some("rel"), 7),
            PathBuf::from("/tmp/hrtf-linux-tray-7.lock")
        );
    }

    #[test]
    fn second_lock_is_refused_until_first_dropped() {
        let p = std::env::temp_dir().join(format!("hrtf-tray-test-{}.lock", std::process::id()));
        let a = acquire_lock(&p).unwrap();
        assert!(matches!(a, Lock::Held(_)));
        assert!(matches!(acquire_lock(&p).unwrap(), Lock::Taken));
        drop(a);
        assert!(matches!(acquire_lock(&p).unwrap(), Lock::Held(_)));
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn detached_spawn_reports_missing() {
        assert!(spawn_detached(&["/nonexistent/prog".into()]).is_err());
        assert!(spawn_detached(&[]).is_err());
        assert!(spawn_detached(&["/bin/true".into()]).is_ok());
    }
}
