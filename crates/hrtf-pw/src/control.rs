//! Control socket (non-RT thread): a Unix stream socket, one request line per
//! connection, one reply line. D-025.
//!
//! Requests: `status` (flat JSON object), `bypass on|off|toggle`, `reset` (rebuild the
//! engine, clears a fatal latch), `ping`, `lease` (reply `ok lease`, then the connection
//! stays open: it counts as one lease until the peer closes it or dies, D-050; `error:
//! exiting` once the node is shutting down, D-061). Replies to errors start with
//! `error:`. Request lines are bounded (4 KiB) and each connection has its own thread
//! with timeouts (D-063).

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::lease::{Leases, Refused};

pub type Handler = Arc<dyn Fn(&str) -> String + Send + Sync>;

/// Longest request / reply line accepted (bytes, newline included).
pub const MAX_LINE: usize = 4096;
/// Total time a client gets to send its request line.
const REQUEST_DEADLINE: Duration = Duration::from_secs(2);
/// Cap on simultaneous connection threads (leases are included); extra connections are dropped.
const MAX_CONNS: u32 = 128;

enum Probe {
    /// Answered `pong`.
    Alive,
    /// Connection refused / no such socket: nobody listens.
    Stale,
    /// Connected or timed out but no `pong`: do not delete.
    Unsure(String),
}

fn probe(path: &Path, timeout: Duration) -> Probe {
    let mut s = match UnixStream::connect(path) {
        Ok(s) => s,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
            ) =>
        {
            return Probe::Stale
        }
        Err(e) => return Probe::Unsure(format!("connect: {e}")),
    };
    s.set_read_timeout(Some(timeout)).ok();
    s.set_write_timeout(Some(timeout)).ok();
    if let Err(e) = s.write_all(b"ping\n") {
        return Probe::Unsure(format!("send: {e}"));
    }
    match read_line(&mut s, Instant::now() + timeout) {
        Ok(l) if l.trim() == "pong" => Probe::Alive,
        Ok(l) => Probe::Unsure(format!("unexpected reply '{}'", l.trim())),
        Err(e) => Probe::Unsure(e),
    }
}

/// A bound control socket: the listener plus the guard that owns the lock and the file.
pub struct Bound {
    pub listener: UnixListener,
    pub guard: SocketGuard,
}

/// Bind the socket (replacing a stale one). An exclusive `flock` on `<sock>.lock` is taken
/// first and held (inside the returned guard) for the node's lifetime, so two nodes of the
/// same name can never both run the stale check / remove / bind sequence (D-090). A live
/// node, or one that accepts the connection but is slow to answer (3 pings, 0.3/0.6/1.2 s),
/// is never displaced.
pub fn bind(path: &Path) -> Result<Bound, String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let mut lock_path = path.as_os_str().to_owned();
    lock_path.push(".lock");
    let lock_path = PathBuf::from(lock_path);
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .map_err(|e| format!("{}: {e}", lock_path.display()))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            return Err(format!(
                "{} is in use by a running node (lock {} held; same node.name twice?)",
                path.display(),
                lock_path.display()
            ))
        }
        Err(std::fs::TryLockError::Error(e)) => {
            return Err(format!("{}: {e}", lock_path.display()))
        }
    }
    if path.exists() {
        let mut why = String::new();
        let mut stale = false;
        for ms in [300u64, 600, 1200] {
            match probe(path, Duration::from_millis(ms)) {
                Probe::Alive => {
                    return Err(format!(
                        "{} is in use by a running node (same node.name twice?)",
                        path.display()
                    ))
                }
                Probe::Stale => {
                    stale = true;
                    break;
                }
                Probe::Unsure(e) => why = e,
            }
        }
        if !stale {
            return Err(format!(
                "{} exists and may belong to a live but unresponsive node ({why}); \
                 not replacing it. Remove it by hand if no hrtf-pw runs",
                path.display()
            ));
        }
        std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let listener = UnixListener::bind(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let id = std::fs::metadata(path)
        .map(|m| (m.dev(), m.ino()))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Bound {
        listener,
        guard: SocketGuard {
            path: path.to_path_buf(),
            id,
            _lock: lock,
        },
    })
}

/// Read one line (at most `MAX_LINE` bytes) before `deadline`. The newline is stripped.
fn read_line(s: &mut UnixStream, deadline: Instant) -> Result<String, String> {
    let mut line = Vec::new();
    let mut buf = [0u8; 256];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("timed out".into());
        }
        s.set_read_timeout(Some(left)).ok();
        match s.read(&mut buf) {
            Ok(0) => return Err("closed before end of line".into()),
            Ok(n) => {
                if let Some(i) = buf[..n].iter().position(|&b| b == b'\n') {
                    line.extend_from_slice(&buf[..i]);
                    if line.len() >= MAX_LINE {
                        return Err("line too long".into());
                    }
                    return Ok(String::from_utf8_lossy(&line).into_owned());
                }
                line.extend_from_slice(&buf[..n]);
                if line.len() >= MAX_LINE {
                    return Err("line too long".into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.to_string()),
        }
    }
}

struct ConnSlot(Arc<AtomicU32>);
impl Drop for ConnSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Serve forever on the calling thread. Every connection gets its own short-lived
/// thread, so a slow or silent client can never stall the accept loop.
pub fn serve(listener: UnixListener, handler: Handler, leases: Arc<Leases>) {
    let conns = Arc::new(AtomicU32::new(0));
    for conn in listener.incoming() {
        let Ok(s) = conn else { continue };
        if conns.fetch_add(1, Ordering::SeqCst) >= MAX_CONNS {
            conns.fetch_sub(1, Ordering::SeqCst);
            continue; // drop: the client sees EOF
        }
        let slot = ConnSlot(Arc::clone(&conns));
        let (h, l) = (Arc::clone(&handler), Arc::clone(&leases));
        let spawned = std::thread::Builder::new()
            .name("hrtf-conn".into())
            .spawn(move || {
                let _slot = slot;
                handle(s, &h, &l);
            });
        if spawned.is_err() {
            let _ = std::io::stderr().write_all(b"hrtf-pw: cannot spawn connection thread\n");
        }
    }
}

fn handle(mut s: UnixStream, handler: &Handler, leases: &Arc<Leases>) {
    let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
    let line = match read_line(&mut s, Instant::now() + REQUEST_DEADLINE) {
        Ok(l) => l,
        Err(e) => {
            let _ = s.write_all(format!("error: bad request ({e})\n").as_bytes());
            return;
        }
    };
    let req = line.trim();
    if req == "lease" {
        hold_lease(s, leases);
        return;
    }
    let reply = handler(req);
    let _ = s.write_all(reply.as_bytes());
    let _ = s.write_all(b"\n");
}

/// Answer `ok lease` and keep `s` open until the peer closes it (a killed peer is closed
/// by the kernel; with fd inheritance, when the last descendant holding the fd is gone).
/// The lease is counted for that long. This runs on the connection's own thread.
fn hold_lease(mut s: UnixStream, leases: &Arc<Leases>) {
    let guard = match leases.acquire() {
        Ok(g) => g,
        Err(Refused::TooMany) => {
            let _ = s.write_all(b"error: too many leases\n");
            return;
        }
        Err(Refused::Exiting) => {
            let _ = s.write_all(b"error: exiting\n");
            return;
        }
    };
    if s.write_all(b"ok lease\n").is_err() {
        return;
    }
    let _guard = guard;
    let _ = s.set_read_timeout(None);
    let mut buf = [0u8; 64];
    // Anything the peer sends is ignored; EOF or an error ends the lease.
    while matches!(s.read(&mut buf), Ok(n) if n > 0) {}
}

/// Client side: send one request, return the reply line.
pub fn request(path: &Path, req: &str, timeout: Duration) -> Result<String, String> {
    let mut s = UnixStream::connect(path).map_err(|e| format!("{}: {e}", path.display()))?;
    s.set_read_timeout(Some(timeout)).ok();
    s.set_write_timeout(Some(timeout)).ok();
    s.write_all(req.as_bytes())
        .and_then(|_| s.write_all(b"\n"))
        .map_err(|e| format!("send: {e}"))?;
    let mut line = String::new();
    BufReader::new(s.take(MAX_LINE as u64))
        .read_line(&mut line)
        .map_err(|e| format!("recv: {e}"))?;
    Ok(line.trim_end().to_string())
}

/// Removes the socket file when dropped, but only if it is still the very file this node
/// bound (dev/ino), then releases the lock. The lock file itself is never removed.
pub struct SocketGuard {
    path: PathBuf,
    id: (u64, u64),
    _lock: std::fs::File,
}
impl Drop for SocketGuard {
    fn drop(&mut self) {
        if let Ok(m) = std::fs::metadata(&self.path) {
            if (m.dev(), m.ino()) == self.id {
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let dir = std::env::temp_dir().join(format!("hrtf-ctl-test-{}", std::process::id()));
        let p = dir.join("t.sock");
        let b = bind(&p).unwrap();
        let l = b.listener;
        let h: Handler = Arc::new(|r: &str| match r {
            "ping" => "pong".into(),
            other => format!("error: unknown '{other}'"),
        });
        let leases = Arc::new(Leases::default());
        let lc = Arc::clone(&leases);
        std::thread::spawn(move || serve(l, h, lc));
        assert_eq!(request(&p, "ping", Duration::from_secs(1)).unwrap(), "pong");
        assert!(request(&p, "x", Duration::from_secs(1))
            .unwrap()
            .starts_with("error:"));
        // A second bind on a live socket is refused.
        assert!(bind(&p).is_err());
        // Leases: held while the connection is open, released on close.
        let mut a = UnixStream::connect(&p).unwrap();
        a.write_all(b"lease\n").unwrap();
        let mut r = BufReader::new(a.try_clone().unwrap());
        let mut l1 = String::new();
        r.read_line(&mut l1).unwrap();
        assert_eq!(l1.trim(), "ok lease");
        assert_eq!(leases.count(), 1);
        // other requests still work meanwhile
        assert_eq!(request(&p, "ping", Duration::from_secs(1)).unwrap(), "pong");
        drop(r);
        drop(a);
        for _ in 0..100 {
            if leases.count() == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(leases.count(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn hardening_silent_client_oversize_and_exiting() {
        let dir = std::env::temp_dir().join(format!("hrtf-ctl-hard-{}", std::process::id()));
        let p = dir.join("t.sock");
        let b = bind(&p).unwrap();
        let l = b.listener;
        let h: Handler = Arc::new(|r: &str| match r {
            "ping" => "pong".into(),
            other => format!("error: unknown '{other}'"),
        });
        let leases = Arc::new(Leases::default());
        let lc = Arc::clone(&leases);
        std::thread::spawn(move || serve(l, h, lc));
        // A client that connects and says nothing must not block others.
        let _silent = UnixStream::connect(&p).unwrap();
        let t0 = Instant::now();
        assert_eq!(request(&p, "ping", Duration::from_secs(1)).unwrap(), "pong");
        assert!(t0.elapsed() < Duration::from_millis(500));
        // An oversize line is refused (no newline within the limit).
        let mut big = UnixStream::connect(&p).unwrap();
        big.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let _ = big.write_all(&vec![b'a'; MAX_LINE + 100]);
        let mut r = String::new();
        BufReader::new(&big).read_line(&mut r).unwrap();
        assert!(r.starts_with("error: bad request"), "{r}");
        // After close(), leases are refused with `error: exiting`.
        leases.close();
        assert_eq!(
            request(&p, "lease", Duration::from_secs(1)).unwrap(),
            "error: exiting"
        );
        assert_eq!(request(&p, "ping", Duration::from_secs(1)).unwrap(), "pong");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn bind_replaces_stale_but_not_unresponsive() {
        let dir = std::env::temp_dir().join(format!("hrtf-ctl-stale-{}", std::process::id()));
        let p = dir.join("t.sock");
        std::fs::create_dir_all(&dir).unwrap();
        // stale: a socket file nobody listens on
        drop(UnixListener::bind(&p).unwrap());
        assert!(p.exists());
        drop(bind(&p).expect("stale socket replaced"));
        assert!(!p.exists(), "guard removes its own socket");
        // unresponsive: listening but never answering
        let _ = std::fs::remove_file(&p);
        let l = UnixListener::bind(&p).unwrap();
        let t = std::thread::spawn(move || {
            let _c: Vec<_> = l.incoming().take(3).flatten().collect();
            std::thread::sleep(Duration::from_millis(2500));
        });
        let e = bind(&p).err().unwrap();
        assert!(e.contains("unresponsive"), "{e}");
        assert!(p.exists(), "live socket must not be deleted");
        t.join().unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn concurrent_starts_on_a_stale_socket_leave_exactly_one_node() {
        let dir = std::env::temp_dir().join(format!("hrtf-ctl-race-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.sock");
        drop(UnixListener::bind(&p).unwrap()); // stale socket file
        let barrier = Arc::new(std::sync::Barrier::new(3));
        let (tx, rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let done_rx = Arc::new(std::sync::Mutex::new(done_rx));
        let mut hs = Vec::new();
        for _ in 0..3 {
            let (p, b, tx, d) = (p.clone(), barrier.clone(), tx.clone(), done_rx.clone());
            hs.push(std::thread::spawn(move || {
                b.wait();
                match bind(&p) {
                    Ok(bound) => {
                        let h: Handler = Arc::new(|_| "pong".into());
                        let leases = Arc::new(Leases::default());
                        let l = bound.listener;
                        std::thread::spawn(move || serve(l, h, leases));
                        tx.send(true).unwrap();
                        // keep the guard (lock + file) until told to stop
                        let _ = d.lock().unwrap().recv();
                        drop(bound.guard);
                    }
                    Err(_) => tx.send(false).unwrap(),
                }
            }));
        }
        let wins = (0..3).filter(|_| rx.recv().unwrap()).count();
        assert_eq!(wins, 1, "exactly one node binds");
        // the losers must not have deleted the survivor's socket
        assert_eq!(request(&p, "ping", Duration::from_secs(1)).unwrap(), "pong");
        done_tx.send(()).unwrap();
        for h in hs {
            h.join().unwrap();
        }
        assert!(!p.exists(), "winner's guard removes its socket");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn guard_does_not_delete_a_socket_that_is_no_longer_its_own() {
        let dir = std::env::temp_dir().join(format!("hrtf-ctl-own-{}", std::process::id()));
        let p = dir.join("t.sock");
        let b = bind(&p).unwrap();
        // someone replaced the file behind our back
        std::fs::remove_file(&p).unwrap();
        let other = UnixListener::bind(&p).unwrap();
        drop(b.guard);
        assert!(p.exists(), "a foreign socket must survive our guard");
        drop(other);
        let _ = std::fs::remove_dir_all(dir);
    }
}
