//! `hrtfctl run`: per-launch enable (D-050). Starts the node if needed, holds a lease on
//! it for the lifetime of the wrapped command, runs the command with the sink hint env
//! vars, forwards termination signals, propagates the exit status.
//!
//! Policy: never leave the game silent. Any failure to get a ready node (or a lease) is
//! a loud warning on stderr and the command runs WITHOUT hrtf and without the env hint.
//! The default sink is never touched. The node is started WITHOUT `--target` (D-062):
//! its link-group already prevents loops and the session manager follows the default sink.

use crate::ctl::{Control, Ctx, Lease, Runner, SocketControl, SystemRunner};
use crate::json::{self, Val};
use crate::CliError;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};

#[derive(Debug, PartialEq, Default)]
pub struct Parsed {
    pub name: Option<String>,
    pub profile: Option<String>,
    /// HRTF_LINUX_OFF: run the command plainly.
    pub off: bool,
    /// `--no-inherit-lease` / HRTF_LINUX_NO_INHERIT: the child does NOT get the lease fd
    /// (the wrapper holds the lease itself; the safe variant for containers).
    pub no_inherit_lease: bool,
    /// `--no-env` / HRTF_LINUX_NO_ENV: do not set PIPEWIRE_NODE/PULSE_SINK in the child.
    pub no_env: bool,
    /// `--latency low` / HRTF_LINUX_LATENCY=low: give the child PULSE_PROP with
    /// `pulse.min.req=48/48000` (Wine/Proton then uses a 10 ms period instead of 26.7 ms).
    /// Independent of the hrtf node: applied on every launch path.
    pub latency_low: bool,
    /// The parent's PULSE_PROP (non-empty), kept so the low-latency value is appended to it.
    pub parent_pulse_prop: Option<String>,
    /// Set when HRTF_LINUX_LATENCY held an invalid value (ignored, default used): the launch
    /// must not fail over it, so `run_inner` prints this on stderr and logs it.
    pub latency_warning: Option<String>,
    /// Leading `NAME=value` words before the command (like `env`, D-192): extra environment
    /// for the child. Only the first run of assignments is taken; later words are the
    /// command's own arguments.
    pub assigns: Vec<(String, String)>,
    pub cmd: Vec<String>,
}

/// `NAME=value` with NAME matching `[A-Za-z_][A-Za-z0-9_]*`.
fn parse_assign(w: &str) -> Option<(String, String)> {
    let (k, v) = w.split_once('=')?;
    let mut ch = k.chars();
    let first = ch.next()?;
    if !(first.is_ascii_alphabetic() || first == '_')
        || !ch.all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return None;
    }
    Some((k.to_string(), v.to_string()))
}

/// Index where the command (or its leading assignments) starts: after `--`, after the
/// options, or at the first word not starting with `-`. Only used for log redaction.
fn command_start(argv: &[String]) -> usize {
    let mut i = 0;
    while i < argv.len() {
        let a = argv[i].as_str();
        if a == "--" {
            return i + 1;
        }
        if !a.starts_with('-') {
            return i;
        }
        i += if matches!(a, "--profile" | "--name" | "--latency") {
            2
        } else {
            1
        };
    }
    argv.len()
}

/// `argv` for the log with the values of leading `NAME=value` words masked (names only).
fn redact_argv(argv: &[String]) -> Vec<String> {
    let start = command_start(argv);
    let mut out = argv.to_vec();
    for w in out.iter_mut().skip(start) {
        match parse_assign(w) {
            Some((k, _)) => *w = format!("{k}=<value hidden>"),
            None => break,
        }
    }
    out
}

fn env_flag(env: &dyn Fn(&str) -> Option<String>, k: &str) -> bool {
    env(k).is_some_and(|v| !matches!(v.as_str(), "" | "0" | "false"))
}

fn parse_latency(v: &str) -> Result<bool, CliError> {
    match v.to_ascii_lowercase().as_str() {
        "" | "default" => Ok(false),
        "low" => Ok(true),
        _ => Err(CliError::Usage(format!(
            "invalid latency mode '{v}' (allowed: default, low)"
        ))),
    }
}

/// The PULSE_PROP value for `--latency low`: the parent's value (if any) plus ours.
const LOW_LATENCY_PROP: &str = "pulse.min.req=48/48000";

/// Environment the latency mode adds to the child on EVERY launch path (empty for default).
fn latency_env(p: &Parsed) -> Vec<(String, String)> {
    if !p.latency_low {
        return vec![];
    }
    let v = match p.parent_pulse_prop.as_deref().filter(|s| !s.is_empty()) {
        Some(parent) => format!("{parent} {LOW_LATENCY_PROP}"),
        None => LOW_LATENCY_PROP.to_string(),
    };
    vec![("PULSE_PROP".to_string(), v)]
}

/// Child env that does not depend on the node: latency mode, then the user's own
/// assignments LAST so they win (as with `env A=1 cmd`).
fn base_env(p: &Parsed) -> Vec<(String, String)> {
    let mut e = latency_env(p);
    e.extend(p.assigns.iter().cloned());
    e
}

/// `[--profile P] [--name N] [--latency default|low] [--no-inherit-lease] [--no-env] [--] [NAME=value...] cmd args...`.
/// Options end at `--` or at the first argument not starting with `-` (so `hrtfctl run
/// %command%` works too). Leading `NAME=value` words are environment assignments for the
/// child, like `env` (D-192); everything from the first other word on is the command,
/// verbatim. Flags beat the env vars.
pub fn parse(argv: &[String], env: &dyn Fn(&str) -> Option<String>) -> Result<Parsed, CliError> {
    // An invalid HRTF_LINUX_LATENCY must never block a game launch: warn, use default.
    let (env_latency_low, latency_warning) =
        match parse_latency(&env("HRTF_LINUX_LATENCY").unwrap_or_default()) {
            Ok(b) => (b, None),
            Err(CliError::Usage(m)) => (
                false,
                Some(format!(
                    "HRTF_LINUX_LATENCY ignored, using default: {}",
                    m.replace("invalid latency mode", "invalid value")
                )),
            ),
            Err(e) => return Err(e),
        };
    let mut p = Parsed {
        name: env("HRTF_LINUX_NAME").filter(|s| !s.is_empty()),
        profile: env("HRTF_LINUX_PROFILE").filter(|s| !s.is_empty()),
        off: env_flag(env, "HRTF_LINUX_OFF"),
        no_inherit_lease: env_flag(env, "HRTF_LINUX_NO_INHERIT"),
        no_env: env_flag(env, "HRTF_LINUX_NO_ENV"),
        latency_low: env_latency_low,
        parent_pulse_prop: env("PULSE_PROP").filter(|s| !s.is_empty()),
        latency_warning,
        assigns: vec![],
        cmd: vec![],
    };
    let mut i = 0;
    while i < argv.len() {
        let a = argv[i].as_str();
        if a == "--" {
            i += 1;
            break;
        }
        if !a.starts_with('-') {
            break;
        }
        match a {
            "--no-inherit-lease" => {
                p.no_inherit_lease = true;
                i += 1;
                continue;
            }
            "--no-env" => {
                p.no_env = true;
                i += 1;
                continue;
            }
            _ => {}
        }
        let (key, inline) = match a.split_once('=') {
            Some((k, v)) => (k, Some(v.to_string())),
            None => (a, None),
        };
        if !matches!(key, "--profile" | "--name" | "--latency") {
            return Err(CliError::Usage(format!(
                "unknown option '{a}' (put `--` before the command)"
            )));
        }
        let v = match inline {
            Some(v) => v,
            None => {
                i += 1;
                argv.get(i)
                    .cloned()
                    .ok_or_else(|| CliError::Usage(format!("option '{key}' needs a value")))?
            }
        };
        if v.is_empty() {
            return Err(CliError::Usage(format!("option '{key}' needs a value")));
        }
        if key == "--profile" {
            p.profile = Some(v);
        } else if key == "--latency" {
            p.latency_low = parse_latency(&v)?;
        } else {
            p.name = Some(v);
        }
        i += 1;
    }
    while let Some(kv) = argv.get(i).and_then(|w| parse_assign(w)) {
        p.assigns.push(kv);
        i += 1;
    }
    p.cmd = argv[i..].to_vec();
    if p.cmd.is_empty() {
        return Err(CliError::Usage("run needs a command".into()));
    }
    Ok(p)
}

// ---------------------------------------------------------------- launching

pub trait Launcher {
    /// Run `argv` with `env` added to the inherited environment; return its exit code
    /// (128 + n when killed by signal n). `inherit_fd`: an fd the child (and so its
    /// descendants) must inherit, i.e. its close-on-exec flag is cleared in the child (D-061).
    fn launch(
        &mut self,
        argv: &[String],
        env: &[(String, String)],
        inherit_fd: Option<i32>,
    ) -> Result<i32, String>;
}

/// pid of the running child while it is guaranteed NOT reaped (0 = none).
static CHILD: AtomicI32 = AtomicI32::new(0);
/// Bit n = signal n arrived and is not yet forwarded.
static PENDING: AtomicU32 = AtomicU32::new(0);

extern "C" {
    fn signal(sig: i32, handler: usize) -> usize;
    fn kill(pid: i32, sig: i32) -> i32;
    fn waitid(idtype: i32, id: u32, infop: *mut u8, options: i32) -> i32;
    fn fcntl(fd: i32, cmd: i32, arg: i32) -> i32;
    fn write(fd: i32, buf: *const std::ffi::c_void, n: usize) -> isize;
    fn getpid() -> i32;
    fn clock_gettime(clk: i32, ts: *mut [i64; 2]) -> i32;
}

const SIGS: [i32; 3] = [1, 2, 15]; // HUP, INT, TERM (Linux)
const P_PID: i32 = 1;
const WEXITED: i32 = 4;
const WNOWAIT: i32 = 0x0100_0000;
const F_GETFD: i32 = 1;
const F_SETFD: i32 = 2;
const FD_CLOEXEC: i32 = 1;
const SIG_IGN: usize = 1;
const CLOCK_MONOTONIC: i32 = 1;
const LOG_CAP: u64 = 256 * 1024;

// ---------------------------------------------------------------- run log
//
// Steam discards the wrapper's stderr, so everything is also appended to
// `$XDG_STATE_HOME/hrtf-linux/run.log` (rotated to run.log.1 above 256 KiB). One `write(2)`
// per line on an O_APPEND fd (atomic between concurrent launches). Unwritable = silently off.

/// Log fd (-1 = none). Opened with O_CLOEXEC, so the child never sees it.
static LOG_FD: AtomicI32 = AtomicI32::new(-1);
/// CLOCK_MONOTONIC at wrapper start, ns.
static START_NS: AtomicU64 = AtomicU64::new(0);

fn mono_ns() -> u64 {
    let mut ts = [0i64; 2];
    // SAFETY: ts is a writable timespec (two 64-bit words on Linux x86_64/aarch64).
    unsafe { clock_gettime(CLOCK_MONOTONIC, &mut ts) };
    (ts[0] as u64) * 1_000_000_000 + ts[1] as u64
}

fn elapsed_ms() -> u64 {
    mono_ns().saturating_sub(START_NS.load(Ordering::Relaxed)) / 1_000_000
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ` (UTC) for now.
fn wall_stamp() -> String {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = d.as_secs() as i64;
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // civil-from-days (H. Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let mon = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(mon <= 2);
    format!(
        "{year:04}-{mon:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        d.subsec_millis()
    )
}

/// Open the run log (once, at wrapper start). Failure is silent: stderr still has the notes.
fn open_run_log(env: &dyn Fn(&str) -> Option<String>) {
    use std::os::fd::IntoRawFd;
    START_NS.store(mono_ns(), Ordering::Relaxed);
    let base = env("XDG_STATE_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| env("HOME").map(|h| PathBuf::from(h).join(".local/state")));
    let Some(dir) = base.map(|b| b.join("hrtf-linux")) else {
        return;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join("run.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_CAP) {
        let _ = std::fs::rename(&path, dir.join("run.log.1"));
    }
    if let Ok(f) = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&path)
    {
        LOG_FD.store(f.into_raw_fd(), Ordering::SeqCst);
    }
}

/// Append one line to the run log (no-op without a log). Not async-signal-safe.
fn rlog(msg: &str) {
    let fd = LOG_FD.load(Ordering::SeqCst);
    if fd < 0 {
        return;
    }
    let line = format!(
        "{} [{}] +{}ms {msg}\n",
        wall_stamp(),
        std::process::id(),
        elapsed_ms()
    );
    // SAFETY: plain write of an owned buffer to our own fd; errors are ignored on purpose.
    unsafe { write(fd, line.as_ptr().cast(), line.len()) };
}

/// Async-signal-safe log line from the signal handler:
/// `[pid] +Nms <what> <sig>[ -> child <pid>]`.
fn sig_log(what: &[u8], sig: i32, child: i32) {
    let fd = LOG_FD.load(Ordering::SeqCst);
    if fd < 0 {
        return;
    }
    let mut buf = [0u8; 160];
    let mut n = 0;
    let mut put = |s: &[u8]| {
        for &b in s {
            if n < buf.len() - 1 {
                buf[n] = b;
                n += 1;
            }
        }
    };
    let num = |mut v: u64, put: &mut dyn FnMut(&[u8])| {
        let mut t = [0u8; 20];
        let mut i = t.len();
        loop {
            i -= 1;
            t[i] = b'0' + (v % 10) as u8;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        put(&t[i..]);
    };
    // SAFETY: getpid is async-signal-safe.
    let pid = unsafe { getpid() };
    put(b"[");
    num(pid as u64, &mut put);
    put(b"] +");
    num(elapsed_ms(), &mut put);
    put(b"ms ");
    put(what);
    put(b" ");
    num(sig as u64, &mut put);
    if child > 0 {
        put(b" -> child ");
        num(child as u64, &mut put);
    }
    put(b"\n");
    // SAFETY: write is async-signal-safe; buf[..n] is initialised.
    unsafe { write(fd, buf.as_ptr().cast(), n) };
}

/// Human text for a wait outcome.
fn describe_status(code: Option<i32>, sig: Option<i32>) -> String {
    match (code, sig) {
        (Some(c), _) => format!("exited with code {c}"),
        (None, Some(s)) => format!("killed by signal {s}"),
        _ => "ended (unknown status)".into(),
    }
}

fn fd_cloexec(fd: i32) -> String {
    // SAFETY: F_GETFD only reads the descriptor flags.
    let r = unsafe { fcntl(fd, F_GETFD, 0) };
    if r < 0 {
        "unknown (fcntl failed)".into()
    } else {
        format!("CLOEXEC={}", r & FD_CLOEXEC != 0)
    }
}

/// Forward every pending signal to `pid`. Each pending bit is consumed by exactly one
/// `swap`, so a signal is delivered once even when the handler and the launcher race.
fn flush_pending(pid: i32) {
    let bits = PENDING.swap(0, Ordering::SeqCst);
    for sig in 1..32 {
        if bits & (1 << sig) != 0 {
            // SAFETY: kill is async-signal-safe; `pid` is a child that is not reaped yet.
            unsafe { kill(pid, sig) };
            sig_log(b"forwarded signal", sig, pid);
        }
    }
}

extern "C" fn on_signal(sig: i32) {
    sig_log(b"received signal", sig, 0);
    PENDING.fetch_or(1 << sig, Ordering::SeqCst);
    let pid = CHILD.load(Ordering::SeqCst);
    if pid > 0 {
        flush_pending(pid);
    }
}

pub struct SystemLauncher;

impl Launcher for SystemLauncher {
    fn launch(
        &mut self,
        argv: &[String],
        env: &[(String, String)],
        inherit_fd: Option<i32>,
    ) -> Result<i32, String> {
        use std::os::unix::process::CommandExt;
        use std::os::unix::process::ExitStatusExt;
        let (prog, args) = argv.split_first().ok_or("empty command")?;
        PENDING.store(0, Ordering::SeqCst);
        let t_launch = std::time::Instant::now();
        rlog(&format!(
            "exec {prog:?} args={:?} extra_env={:?} (names only) inherit_fd={inherit_fd:?}",
            args,
            env.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>()
        ));
        for s in SIGS {
            // SAFETY: installing a handler that only touches atomics and calls kill.
            let old = unsafe { signal(s, on_signal as extern "C" fn(i32) as usize) };
            if old == SIG_IGN {
                // Started with this signal ignored (nohup-style): keep it ignored so the
                // child inherits the same disposition instead of getting SIG_DFL.
                // SAFETY: restoring the previous disposition.
                unsafe { signal(s, SIG_IGN) };
                rlog(&format!(
                    "signal {s} was ignored at start; left ignored (inherited by the child)"
                ));
            }
        }
        let mut cmd = std::process::Command::new(prog);
        cmd.args(args).envs(env.iter().map(|(k, v)| (k, v)));
        if let Some(fd) = inherit_fd {
            // SAFETY: runs between fork and exec; fcntl is async-signal-safe and only
            // clears FD_CLOEXEC on an fd of the child's own table.
            unsafe {
                cmd.pre_exec(move || {
                    if fcntl(fd, F_SETFD, 0) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        let mut child = cmd.spawn().map_err(|e| {
            rlog(&format!("spawn of {prog:?} failed: {e}"));
            format!("cannot run {prog}: {e}")
        })?;
        let pid = child.id() as i32;
        rlog(&format!("child pid {pid} started"));
        CHILD.store(pid, Ordering::SeqCst);
        // A signal that arrived before the pid was published (consumed once, see flush_pending).
        flush_pending(pid);
        // Wait WITHOUT reaping, then unpublish the pid, then reap: the handler can never
        // signal a pid the kernel may already have recycled.
        let mut info = [0u8; 128]; // siginfo_t
        loop {
            // SAFETY: info is a writable siginfo_t-sized buffer.
            let r = unsafe { waitid(P_PID, pid as u32, info.as_mut_ptr(), WEXITED | WNOWAIT) };
            if r == 0 || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                break;
            }
        }
        CHILD.store(0, Ordering::SeqCst);
        let st = child.wait().map_err(|e| format!("wait: {e}"))?;
        rlog(&format!(
            "child pid {pid} {} after {} ms",
            describe_status(st.code(), st.signal()),
            t_launch.elapsed().as_millis()
        ));
        Ok(st.code().unwrap_or_else(|| 128 + st.signal().unwrap_or(0)))
    }
}

// ---------------------------------------------------------------- the wrapper

/// Where the node binary and profiles come from.
pub struct NodeSetup {
    pub node_bin: String,
    /// `<config dir>/profiles`; a profile NAME is `<dir>/NAME.toml`.
    pub profile_dir: PathBuf,
    pub pid: u32,
    /// `NAME=value` pairs forwarded to a systemd-run node (it gets the user manager's env,
    /// not ours): only the variables that are set (D-091).
    pub env: Vec<String>,
}

impl<R: Runner, C: Control> Ctx<R, C> {
    fn rnote(&mut self, s: String) {
        let s = format!("hrtfctl run: {s}");
        rlog(&s);
        if self.echo {
            eprintln!("{s}");
        }
        self.out.push(s);
    }

    fn rwarn(&mut self, s: String) {
        self.rnote(format!("WARNING: {s}; running WITHOUT hrtf"));
    }

    /// Node status object, `None` if unreachable.
    fn node_status(&mut self) -> Option<json::Obj> {
        let r = self.control.request(&self.socket_path, "status").ok()?;
        json::parse(&r).ok()
    }

    /// Ready = the engine is built or running AND the node's PipeWire connection is alive
    /// AND it is not shutting down. An idle sink (nothing linked yet) stays `starting` until
    /// its first cycle, so `engine_build_ms` is the signal.
    fn node_ready(&mut self) -> bool {
        let Some(o) = self.node_status() else {
            return false;
        };
        if node_exiting(&o) || pw_lost(&o) {
            return false;
        }
        let state = matches!(json::get(&o, "state"), Some(Val::Str(s)) if s != "starting");
        let built = matches!(json::get(&o, "engine_build_ms"), Some(Val::Num(n)) if n.parse::<f64>().is_ok_and(|x| x > 0.0));
        state || built
    }

    /// Poll until ready; bounded by `2 * poll_attempts` polls AND by that many
    /// `poll_interval`s of wall time (~10 s real), whatever the individual requests cost.
    fn wait_ready(&mut self) -> bool {
        let start = std::time::Instant::now();
        let budget = self
            .poll_interval
            .saturating_mul(self.poll_attempts.saturating_mul(2));
        for i in 0..self.poll_attempts.saturating_mul(2) {
            if i > 0 {
                if !budget.is_zero() && start.elapsed() >= budget {
                    return false;
                }
                std::thread::sleep(self.poll_interval);
            }
            if self.node_ready() {
                return true;
            }
        }
        false
    }

    /// Wait (bounded by polls AND wall time, like `wait_ready`) until nothing answers on
    /// the node's socket any more.
    fn wait_gone(&mut self) -> bool {
        let start = std::time::Instant::now();
        let budget = self
            .poll_interval
            .saturating_mul(self.poll_attempts.saturating_mul(2));
        for i in 0..self.poll_attempts {
            if i > 0 {
                if !budget.is_zero() && start.elapsed() >= budget {
                    return false;
                }
                std::thread::sleep(self.poll_interval);
            }
            if self.node_status().is_none() {
                return true;
            }
        }
        false
    }

    /// Start a node that exits when idle. Err = reason.
    fn start_node(&mut self, setup: &NodeSetup, profile: Option<&str>) -> Result<(), String> {
        let mut node: Vec<String> = vec![setup.node_bin.clone(), "--exit-when-idle".into()];
        if self.name != crate::ctl::DEFAULT_NAME {
            node.extend(["--name".into(), self.name.clone()]);
        }
        if let Some(pr) = profile {
            let f = setup.profile_dir.join(format!("{pr}.toml"));
            if !f.exists() {
                return Err(format!("profile file {} not found", f.display()));
            }
            node.extend(["--config".into(), f.display().to_string()]);
        }
        // No target (D-062): the node's link-group prevents loops and the session
        // manager routes its output to whatever the default sink is, following changes.
        // `--target ""` also overrides a `[node] target` in the user's hrtf.toml (D-091).
        node.extend(["--target".into(), String::new()]);
        let unit = format!("hrtf-linux-{}", setup.pid);
        let mut sd: Vec<String> = ["--user", "--collect", "--quiet", "--unit"]
            .map(String::from)
            .into();
        sd.push(unit);
        for e in &setup.env {
            sd.extend(["-E".into(), e.clone()]);
        }
        sd.push("--".into());
        sd.extend(node.iter().cloned());
        let sd_ref: Vec<&str> = sd.iter().map(String::as_str).collect();
        let via_systemd = match self.runner.run("systemd-run", &sd_ref) {
            Ok(o) if o.code == 0 => {
                rlog(&format!("node started via systemd-run unit {}", sd[4]));
                return Ok(());
            }
            Ok(o) => format!("systemd-run exit {}: {}", o.code, o.stderr.trim()),
            Err(e) => e,
        };
        let node_ref: Vec<&str> = node[1..].iter().map(String::as_str).collect();
        rlog(&format!(
            "systemd-run failed ({via_systemd}); starting the node directly"
        ));
        self.runner
            .spawn_detached(&node[0], &node_ref)
            .map(|()| rlog("node started directly (detached)"))
            .map_err(|e| format!("{via_systemd}; direct start: {e}"))
    }

    /// Get a node (start it if needed), wait until it is ready, take a lease on it.
    fn acquire(&mut self, p: &Parsed, setup: &NodeSetup) -> Attempt {
        match self.node_status() {
            None => {
                if let Err(e) = self.start_node(setup, p.profile.as_deref()) {
                    return Attempt::Failed(format!("cannot start the node: {e}"));
                }
            }
            Some(o) if node_exiting(&o) => return Attempt::Exiting,
            Some(_) if p.profile.is_some() => {
                self.rnote("node already running; --profile ignored".into())
            }
            Some(_) => {}
        }
        let t0 = std::time::Instant::now();
        let ready = self.wait_ready();
        rlog(&format!(
            "readiness wait: {} after {} ms",
            if ready { "ready" } else { "NOT ready" },
            t0.elapsed().as_millis()
        ));
        if !ready {
            let s = self.socket_path.display().to_string();
            return Attempt::Failed(format!("hrtf node not ready (no usable status on {s})"));
        }
        match self.control.lease(&self.socket_path) {
            Ok(l) => Attempt::Leased(l),
            Err(e) if e.contains("exiting") => Attempt::Exiting,
            Err(e) => Attempt::Failed(format!("cannot take a lease on the node: {e}")),
        }
    }

    /// Returns the command's exit code.
    ///
    /// A node that is shutting down refuses leases (D-061): we wait (bounded) for it to be
    /// gone, start a fresh one, and try once more; if that fails too the game runs plain.
    pub fn run_cmd(
        &mut self,
        p: &Parsed,
        setup: &NodeSetup,
        launcher: &mut dyn Launcher,
    ) -> Result<i32, CliError> {
        if p.latency_low {
            rlog(
                if p.parent_pulse_prop
                    .as_deref()
                    .is_some_and(|s| !s.is_empty())
                {
                    "latency low: pulse.min.req=48/48000 appended to the parent's PULSE_PROP in the child"
                } else {
                    "latency low: child PULSE_PROP set (pulse.min.req=48/48000)"
                },
            );
        }
        let plain =
            |l: &mut dyn Launcher| l.launch(&p.cmd, &base_env(p), None).map_err(CliError::Fail);
        if p.off {
            self.rnote("HRTF_LINUX_OFF set; running without hrtf".into());
            return plain(launcher);
        }
        let mut result = self.acquire(p, setup);
        if matches!(result, Attempt::Exiting) {
            self.rnote(
                "the node is shutting down; waiting for it, then starting a fresh one".into(),
            );
            if !self.wait_gone() {
                self.rwarn("the old node did not go away".into());
                return plain(launcher);
            }
            result = self.acquire(p, setup);
        }
        let lease = match result {
            Attempt::Leased(l) => l,
            Attempt::Exiting => {
                self.rwarn("the node keeps shutting down".into());
                return plain(launcher);
            }
            Attempt::Failed(e) => {
                self.rwarn(e);
                return plain(launcher);
            }
        };
        let mut env: Vec<(String, String)> = if p.no_env {
            rlog("--no-env: PIPEWIRE_NODE/PULSE_SINK NOT set in the child");
            vec![]
        } else {
            vec![
                ("PIPEWIRE_NODE".to_string(), self.name.clone()),
                ("PULSE_SINK".to_string(), self.name.clone()),
            ]
        };
        // Latency mode, then the user's own assignments last so they win.
        env.extend(base_env(p));
        // The child inherits the lease socket (D-061): the lease lives as long as ANY
        // descendant holds it, so launchers that background the real game and a SIGKILLed
        // wrapper both keep the node alive until the game itself is gone.
        // `no_inherit_lease`: the wrapper alone holds it (containers close/keep unknown fds).
        let fd = lease.raw_fd();
        match fd {
            Some(n) => rlog(&format!(
                "lease fd {n} ({}); mode: {}",
                fd_cloexec(n),
                if p.no_inherit_lease {
                    "--no-inherit-lease (CLOEXEC kept, wrapper holds the lease)"
                } else {
                    "inherit (CLOEXEC cleared in the child)"
                }
            )),
            None => rlog("no lease fd available"),
        }
        let code = launcher
            .launch(&p.cmd, &env, if p.no_inherit_lease { None } else { fd })
            .map_err(CliError::Fail);
        drop(lease); // our copy; the kernel closes the rest when the descendants end
        code
    }
}

enum Attempt {
    Leased(Box<dyn Lease>),
    Exiting,
    Failed(String),
}

fn node_exiting(o: &json::Obj) -> bool {
    matches!(json::get(o, "exiting"), Some(Val::Bool(true)))
}

/// The node reports its PipeWire connection as anything but `connected` (absent = older node).
fn pw_lost(o: &json::Obj) -> bool {
    json::get(o, "pipewire").is_some_and(|v| !matches!(v, Val::Str(s) if s == "connected"))
}

pub fn run(argv: &[String]) -> Result<u8, CliError> {
    let env = |k: &str| std::env::var(k).ok();
    open_run_log(&env);
    rlog(&format!(
        "hrtfctl run start: argv={:?} cwd={:?} PIPEWIRE_NODE={:?} PULSE_SINK={:?} (set before us)",
        redact_argv(argv),
        std::env::current_dir().ok(),
        env("PIPEWIRE_NODE"),
        env("PULSE_SINK")
    ));
    let r = run_inner(argv, &env);
    match &r {
        Ok(code) => rlog(&format!("hrtfctl run end: returning exit code {code}")),
        Err(CliError::Usage(m)) => rlog(&format!("hrtfctl run end: usage error: {m}")),
        Err(CliError::Fail(m)) => rlog(&format!("hrtfctl run end: error: {m}")),
    }
    r
}

fn run_inner(argv: &[String], env: &dyn Fn(&str) -> Option<String>) -> Result<u8, CliError> {
    let p = parse(argv, env)?;
    if let Some(w) = &p.latency_warning {
        eprintln!("hrtfctl run: warning: {w}");
        rlog(&format!("warning: {w}"));
    }
    rlog(&format!(
        "parsed: cmd={:?} env_assignments={:?} (names only) profile={:?} name={:?} off={} no_inherit_lease={} no_env={} latency={}",
        p.cmd,
        p.assigns.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
        p.profile,
        p.name,
        p.off,
        p.no_inherit_lease,
        p.no_env,
        if p.latency_low { "low" } else { "default" }
    ));
    let mut ctx = Ctx::<SystemRunner, SocketControl>::from_env(p.name.as_deref(), None)?;
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(PathBuf::from));
    let sibling = exe_dir.map(|d| d.join("hrtf-pw")).filter(|f| f.exists());
    let cfg_base = env("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_default();
    let setup = NodeSetup {
        node_bin: sibling
            .map(|f| f.display().to_string())
            .unwrap_or_else(|| "hrtf-pw".into()),
        profile_dir: cfg_base.join("hrtf-linux/profiles"),
        pid: std::process::id(),
        env: ["HRTF_LINUX_DATA", "XDG_CONFIG_HOME"]
            .iter()
            .filter_map(|k| env(k).map(|v| format!("{k}={v}")))
            .collect(),
    };
    let code = ctx.run_cmd(&p, &setup, &mut SystemLauncher)?;
    Ok(code.clamp(0, 255) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ctl::CmdOut;
    use std::path::Path;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;
    use std::time::Duration;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }
    fn noenv(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn parse_forms() {
        let p = parse(&v(&["--", "env", "FOO=1", "/bin/game", "--x"]), &noenv).unwrap();
        assert_eq!(p.cmd, v(&["env", "FOO=1", "/bin/game", "--x"]));
        // no `--`: first non-dash argument starts the command
        let p = parse(&v(&["%cmd%", "--profile", "x"]), &noenv).unwrap();
        assert_eq!(p.cmd, v(&["%cmd%", "--profile", "x"]));
        assert_eq!(p.profile, None);
        // options, then `--`, command keeps its own `--` and dashes
        let p = parse(
            &v(&["--profile", "fps", "--name=my.sink", "--", "sh", "--", "-c"]),
            &noenv,
        )
        .unwrap();
        assert_eq!(p.profile.as_deref(), Some("fps"));
        assert_eq!(p.name.as_deref(), Some("my.sink"));
        assert_eq!(p.cmd, v(&["sh", "--", "-c"]));
        // Steam style: reaper/proton chain, spaces and empty args preserved
        let p = parse(
            &v(&[
                "--",
                "env",
                "A=b c",
                "/s/reaper",
                "SteamLaunch",
                "AppId=1",
                "--",
                "",
                "g",
            ]),
            &noenv,
        )
        .unwrap();
        assert_eq!(p.cmd.len(), 9 - 1);
        assert_eq!(p.cmd[7], "g");
        assert!(matches!(parse(&v(&[]), &noenv), Err(CliError::Usage(_))));
        assert!(matches!(
            parse(&v(&["--"]), &noenv),
            Err(CliError::Usage(_))
        ));
        assert!(matches!(
            parse(&v(&["--bogus", "x"]), &noenv),
            Err(CliError::Usage(_))
        ));
        assert!(matches!(
            parse(&v(&["--profile"]), &noenv),
            Err(CliError::Usage(_))
        ));
    }

    #[test]
    fn parse_env_fallbacks() {
        let env = |k: &str| match k {
            "HRTF_LINUX_PROFILE" => Some("envp".to_string()),
            "HRTF_LINUX_NAME" => Some("envn".to_string()),
            "HRTF_LINUX_OFF" => Some("1".to_string()),
            _ => None,
        };
        let p = parse(&v(&["game"]), &env).unwrap();
        assert!(p.off);
        assert_eq!(p.profile.as_deref(), Some("envp"));
        let p = parse(&v(&["--profile", "flag", "game"]), &env).unwrap();
        assert_eq!(p.profile.as_deref(), Some("flag"));
        assert_eq!(p.name.as_deref(), Some("envn"));
        let off0 = |k: &str| (k == "HRTF_LINUX_OFF").then(|| "0".to_string());
        assert!(!parse(&v(&["g"]), &off0).unwrap().off);
    }

    // ---- fakes

    struct Probe(Arc<AtomicUsize>);
    impl Drop for Probe {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    impl Lease for Probe {
        fn raw_fd(&self) -> Option<i32> {
            Some(4242)
        }
    }

    struct FakeCtl {
        /// state replies per `status` call (last repeats); None = unreachable.
        /// Special states: "exiting" (exiting:true), "lost" (pipewire:"lost").
        states: Vec<Option<&'static str>>,
        n: usize,
        leases: Arc<AtomicUsize>,
        lease_ok: bool,
        /// the first `lease` call answers `error: exiting`
        exiting_once: bool,
    }
    impl Control for FakeCtl {
        fn request(&mut self, _s: &Path, req: &str) -> Result<String, String> {
            assert_eq!(req, "status");
            let i = self.n.min(self.states.len() - 1);
            self.n += 1;
            match self.states[i] {
                Some(s) => Ok(format!(
                    "{{\"state\":\"{}\",\"pipewire\":\"{}\",\"exiting\":{},\"leases\":0,\"engine_build_ms\":0.0}}",
                    if matches!(s, "exiting" | "lost") { "running" } else { s },
                    if s == "lost" { "lost" } else { "connected" },
                    s == "exiting"
                )),
                None => Err("refused".into()),
            }
        }
        fn lease(&mut self, _s: &Path) -> Result<Box<dyn Lease>, String> {
            if !self.lease_ok {
                return Err("too many leases".into());
            }
            if std::mem::take(&mut self.exiting_once) {
                return Err("error: exiting".into());
            }
            self.leases.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(Probe(Arc::clone(&self.leases))))
        }
    }

    #[derive(Default)]
    struct FakeRun {
        calls: Vec<String>,
        sd_code: i32,
        detached: Vec<String>,
    }
    impl Runner for FakeRun {
        fn run(&mut self, prog: &str, args: &[&str]) -> Result<CmdOut, String> {
            self.calls.push(format!("{prog} {}", args.join(" ")));
            Ok(CmdOut {
                code: self.sd_code,
                stdout: String::new(),
                stderr: "boom".into(),
            })
        }
        fn spawn_detached(&mut self, prog: &str, args: &[&str]) -> Result<(), String> {
            self.detached.push(format!("{prog} {}", args.join(" ")));
            Ok(())
        }
    }

    type Seen = (Vec<String>, Vec<(String, String)>, usize);
    struct FakeLaunch {
        seen: Vec<Seen>,
        fds: Vec<Option<i32>>,
        leases: Arc<AtomicUsize>,
        code: i32,
    }
    impl Launcher for FakeLaunch {
        fn launch(
            &mut self,
            a: &[String],
            e: &[(String, String)],
            fd: Option<i32>,
        ) -> Result<i32, String> {
            self.fds.push(fd);
            self.seen
                .push((a.to_vec(), e.to_vec(), self.leases.load(Ordering::SeqCst)));
            Ok(self.code)
        }
    }

    fn ctx(
        states: Vec<Option<&'static str>>,
        lease_ok: bool,
        r: FakeRun,
    ) -> (Ctx<FakeRun, FakeCtl>, Arc<AtomicUsize>) {
        let leases = Arc::new(AtomicUsize::new(0));
        let c = Ctx {
            runner: r,
            control: FakeCtl {
                states,
                n: 0,
                leases: Arc::clone(&leases),
                lease_ok,
                exiting_once: false,
            },
            state_path: PathBuf::new(),
            socket_path: PathBuf::from("/nonexistent/hrtf.sink.sock"),
            name: "hrtf.sink".into(),
            unit: "u".into(),
            poll_attempts: 3,
            poll_interval: Duration::ZERO,
            echo: false,
            out: vec![],
        };
        (c, leases)
    }

    fn setup() -> NodeSetup {
        NodeSetup {
            node_bin: "/bin/hrtf-pw".into(),
            profile_dir: PathBuf::from("/nonexistent/profiles"),
            pid: 77,
            env: vec![],
        }
    }

    fn launcher(leases: &Arc<AtomicUsize>, code: i32) -> FakeLaunch {
        FakeLaunch {
            seen: vec![],
            fds: vec![],
            leases: Arc::clone(leases),
            code,
        }
    }

    fn pr(cmd: &[&str]) -> Parsed {
        Parsed {
            cmd: v(cmd),
            ..Default::default()
        }
    }

    #[test]
    fn leading_assignments_become_child_env() {
        let kv = |k: &str, x: &str| (k.to_string(), x.to_string());
        let p = parse(
            &v(&[
                "--",
                "LD_PRELOAD=/x/y.so",
                "PROTON_X=1",
                "_e1=",
                "game",
                "A=2",
                "--b",
            ]),
            &noenv,
        )
        .unwrap();
        assert_eq!(
            p.assigns,
            vec![
                kv("LD_PRELOAD", "/x/y.so"),
                kv("PROTON_X", "1"),
                kv("_e1", "")
            ]
        );
        // an assignment-looking LATER argument stays an argument
        assert_eq!(p.cmd, v(&["game", "A=2", "--b"]));
        // after options and without `--`
        let p = parse(&v(&["--no-env", "A=1", "game"]), &noenv).unwrap();
        assert!(p.no_env);
        assert_eq!((p.assigns, p.cmd), (vec![kv("A", "1")], v(&["game"])));
        // `env` itself is a real program: its assignments are untouched
        let p = parse(&v(&["--", "env", "FOO=1", "game"]), &noenv).unwrap();
        assert!(p.assigns.is_empty());
        // program names containing '=' that are not valid names stay programs
        for prog in ["/opt/a=b/game", "./x=y", "-x=1", "1A=2", "a-b=1", "=1"] {
            let p = parse(&v(&["--", "A=1", prog, "B=2"]), &noenv).unwrap();
            assert_eq!(p.assigns, vec![kv("A", "1")], "{prog}");
            assert_eq!(p.cmd, v(&[prog, "B=2"]), "{prog}");
        }
        // only assignments: no command
        assert!(matches!(
            parse(&v(&["--", "A=1"]), &noenv),
            Err(CliError::Usage(_))
        ));
    }

    #[test]
    fn assignments_are_redacted_in_the_log_line() {
        let r = redact_argv(&v(&[
            "--no-env",
            "--",
            "SECRET=hunter2",
            "B=2",
            "game",
            "C=3",
        ]));
        assert_eq!(
            r,
            v(&[
                "--no-env",
                "--",
                "SECRET=<value hidden>",
                "B=<value hidden>",
                "game",
                "C=3"
            ])
        );
        let r = redact_argv(&v(&["--name", "n", "A=1", "g"]));
        assert_eq!(r, v(&["--name", "n", "A=<value hidden>", "g"]));
    }

    #[test]
    fn assignments_reach_launcher_with_and_without_hrtf() {
        let kv = |k: &str, x: &str| (k.to_string(), x.to_string());
        let (mut c, leases) = ctx(vec![Some("running")], true, FakeRun::default());
        let mut l = launcher(&leases, 0);
        let mut p = pr(&["game"]);
        p.assigns = vec![kv("A", "1"), kv("PULSE_SINK", "mine")];
        c.run_cmd(&p, &setup(), &mut l).unwrap();
        let (_, env, _) = &l.seen[0];
        assert!(env.contains(&kv("A", "1")));
        assert_eq!(env.last(), Some(&kv("PULSE_SINK", "mine")), "user wins");
        // HRTF_LINUX_OFF: plain run still gets them
        p.off = true;
        let mut l = launcher(&leases, 0);
        c.run_cmd(&p, &setup(), &mut l).unwrap();
        assert_eq!(l.seen[0].1, p.assigns);
    }

    #[test]
    fn running_node_is_leased_not_started() {
        let (mut c, leases) = ctx(vec![Some("running")], true, FakeRun::default());
        let mut l = launcher(&leases, 7);
        let code = c.run_cmd(&pr(&["game", "-x"]), &setup(), &mut l).unwrap();
        assert_eq!(code, 7);
        assert!(c.runner.calls.is_empty(), "{:?}", c.runner.calls);
        let (argv, env, held) = &l.seen[0];
        assert_eq!(argv, &v(&["game", "-x"]));
        assert!(env.contains(&("PIPEWIRE_NODE".into(), "hrtf.sink".into())));
        assert!(env.contains(&("PULSE_SINK".into(), "hrtf.sink".into())));
        assert_eq!(*held, 1, "lease held while the command runs");
        assert_eq!(
            l.fds,
            vec![Some(4242)],
            "the lease fd is passed to the launcher"
        );
        assert_eq!(leases.load(Ordering::SeqCst), 0, "lease closed after");
    }

    #[test]
    fn starts_node_via_systemd_run_without_target_and_waits() {
        let r = FakeRun::default();
        let (mut c, leases) = ctx(vec![None, Some("starting"), Some("running")], true, r);
        let mut l = launcher(&leases, 0);
        let p = Parsed {
            name: None,
            ..pr(&["g"])
        };
        assert_eq!(c.run_cmd(&p, &setup(), &mut l).unwrap(), 0);
        let sd = c
            .runner
            .calls
            .iter()
            .find(|s| s.starts_with("systemd-run"))
            .unwrap();
        assert_eq!(
            sd,
            "systemd-run --user --collect --quiet --unit hrtf-linux-77 -- /bin/hrtf-pw --exit-when-idle --target "
        );
        assert_eq!(l.seen.len(), 1);
        assert_eq!(l.seen[0].1.len(), 2);
        // the default sink is neither read nor set; `--target ""` ignores a config target (D-062, D-091)
        assert!(c.runner.calls.iter().all(|s| !s.contains("pw-metadata")));
    }

    #[test]
    fn systemd_run_gets_the_callers_env() {
        let (mut c, leases) = ctx(vec![None, Some("running")], true, FakeRun::default());
        let mut l = launcher(&leases, 0);
        let mut st = setup();
        st.env = v(&["HRTF_LINUX_DATA=/d", "XDG_CONFIG_HOME=/c"]);
        c.run_cmd(&pr(&["g"]), &st, &mut l).unwrap();
        let sd = c
            .runner
            .calls
            .iter()
            .find(|s| s.starts_with("systemd-run"))
            .unwrap();
        assert!(
            sd.contains("-E HRTF_LINUX_DATA=/d -E XDG_CONFIG_HOME=/c -- /bin/hrtf-pw"),
            "{sd}"
        );
    }

    #[test]
    fn systemd_failure_falls_back_to_detached() {
        let r = FakeRun {
            sd_code: 1,
            ..Default::default()
        };
        let (mut c, leases) = ctx(vec![None, Some("running")], true, r);
        let mut l = launcher(&leases, 0);
        c.run_cmd(&pr(&["g"]), &setup(), &mut l).unwrap();
        assert_eq!(
            c.runner.detached,
            vec!["/bin/hrtf-pw --exit-when-idle --target "]
        );
        assert_eq!(l.seen[0].1.len(), 2);
    }

    #[test]
    fn node_never_ready_runs_plain_with_warning() {
        let (mut c, leases) = ctx(vec![None], true, FakeRun::default());
        let mut l = launcher(&leases, 3);
        assert_eq!(c.run_cmd(&pr(&["g"]), &setup(), &mut l).unwrap(), 3);
        assert!(l.seen[0].1.is_empty(), "no env hint without a node");
        assert!(c
            .out
            .iter()
            .any(|s| s.contains("WARNING") && s.contains("WITHOUT hrtf")));
    }

    #[test]
    fn lease_failure_and_missing_profile_and_off_run_plain() {
        let (mut c, leases) = ctx(vec![Some("running")], false, FakeRun::default());
        let mut l = launcher(&leases, 0);
        c.run_cmd(&pr(&["g"]), &setup(), &mut l).unwrap();
        assert!(l.seen[0].1.is_empty());
        assert!(c.out.iter().any(|s| s.contains("lease")));

        let (mut c, leases) = ctx(vec![None], true, FakeRun::default());
        let mut l = launcher(&leases, 0);
        let p = Parsed {
            profile: Some("nope".into()),
            ..pr(&["g"])
        };
        c.run_cmd(&p, &setup(), &mut l).unwrap();
        assert!(l.seen[0].1.is_empty());
        assert!(c.out.iter().any(|s| s.contains("nope.toml")));

        let (mut c, leases) = ctx(vec![Some("running")], true, FakeRun::default());
        let mut l = launcher(&leases, 0);
        let p = Parsed {
            off: true,
            ..pr(&["g"])
        };
        c.run_cmd(&p, &setup(), &mut l).unwrap();
        assert!(l.seen[0].1.is_empty());
        assert_eq!(c.control.n, 0, "off never contacts the node");
    }

    #[test]
    fn dead_pipewire_connection_is_not_ready() {
        let (mut c, leases) = ctx(vec![Some("lost")], true, FakeRun::default());
        let mut l = launcher(&leases, 0);
        c.run_cmd(&pr(&["g"]), &setup(), &mut l).unwrap();
        assert!(l.seen[0].1.is_empty(), "plain run, no env hint");
        assert!(c.out.iter().any(|s| s.contains("not ready")));
        assert_eq!(leases.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn exiting_node_is_waited_out_and_replaced() {
        // status: exiting x1 (acquire #1 sees it), then gone (wait_gone), then absent ->
        // start a fresh node, then running.
        let (mut c, leases) = ctx(
            vec![Some("exiting"), None, None, Some("running")],
            true,
            FakeRun::default(),
        );
        let mut l = launcher(&leases, 0);
        c.run_cmd(&pr(&["g"]), &setup(), &mut l).unwrap();
        assert_eq!(
            l.seen[0].1.len(),
            2,
            "second attempt got a lease: {:?}",
            c.out
        );
        assert!(c.runner.calls.iter().any(|s| s.starts_with("systemd-run")));
    }

    #[test]
    fn lease_refused_as_exiting_retries_once_then_runs() {
        let (mut c, leases) = ctx(vec![Some("running")], true, FakeRun::default());
        c.control.exiting_once = true;
        // after the refusal the node "goes away" (status None), then comes back running
        c.control.states = vec![
            Some("running"),
            Some("running"),
            None,
            None,
            Some("running"),
        ];
        let mut l = launcher(&leases, 0);
        c.run_cmd(&pr(&["g"]), &setup(), &mut l).unwrap();
        assert_eq!(l.seen[0].1.len(), 2, "{:?}", c.out);
    }

    // ---- real child processes (sleep / sh only). The signal state is process-global,
    // so these tests must not overlap.
    static REAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn real_child_exit_code_and_env() {
        let _g = REAL.lock().unwrap_or_else(|p| p.into_inner());
        let mut l = SystemLauncher;
        assert_eq!(
            l.launch(&v(&["sh", "-c", "exit 42"]), &[], None).unwrap(),
            42
        );
        let env = [("PIPEWIRE_NODE".to_string(), "hrtf.sink".to_string())];
        let code = l
            .launch(
                &v(&[
                    "sh",
                    "-c",
                    "test \"$PIPEWIRE_NODE\" = hrtf.sink && test \"$HOME\" = \"$EXPECT_HOME\"",
                ]),
                &[
                    env[0].clone(),
                    (
                        "EXPECT_HOME".into(),
                        std::env::var("HOME").unwrap_or_default(),
                    ),
                ],
                None,
            )
            .unwrap();
        assert_eq!(code, 0, "env injected, rest of the environment inherited");
        let code = l
            .launch(&v(&["sh", "-c", "test -z \"$PULSE_SINK\""]), &[], None)
            .unwrap();
        assert_eq!(code, 0, "no leak without injection");
        assert!(l.launch(&v(&["/nonexistent/prog"]), &[], None).is_err());
        assert_eq!(
            l.launch(&v(&["sh", "-c", "kill -9 $$"]), &[], None)
                .unwrap(),
            137
        );
    }

    #[test]
    fn real_signal_forwarded_to_child() {
        let _g = REAL.lock().unwrap_or_else(|p| p.into_inner());
        extern "C" {
            fn getpid() -> i32;
        }
        let t = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(400));
            // SAFETY: signals this test process; on_signal is installed by launch().
            unsafe { kill(getpid(), 15) };
        });
        let t0 = std::time::Instant::now();
        let code = SystemLauncher
            .launch(&v(&["sleep", "20"]), &[], None)
            .unwrap();
        t.join().unwrap();
        assert_eq!(code, 143, "child died of the forwarded SIGTERM");
        assert!(t0.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn real_lease_fd_survives_wrapper_child_exit() {
        use std::io::Read;
        use std::os::fd::AsRawFd;
        use std::os::unix::net::UnixStream;
        let _g = REAL.lock().unwrap_or_else(|p| p.into_inner());
        let (mut node_end, client) = UnixStream::pair().unwrap();
        // The "launcher" shell backgrounds the real game (`sleep 2`) and exits at once.
        let t0 = std::time::Instant::now();
        let code = SystemLauncher
            .launch(
                &v(&["sh", "-c", "sleep 2 &"]),
                &[],
                Some(client.as_raw_fd()),
            )
            .unwrap();
        assert_eq!(code, 0);
        drop(client); // the wrapper's own copy
        node_end
            .set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        let mut b = [0u8; 1];
        let e = node_end
            .read(&mut b)
            .expect_err("lease must still be held by the sleeper");
        assert!(matches!(
            e.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ));
        node_end
            .set_read_timeout(Some(Duration::from_secs(6)))
            .unwrap();
        assert_eq!(
            node_end.read(&mut b).unwrap(),
            0,
            "EOF once the sleeper is gone"
        );
        assert!(t0.elapsed() >= Duration::from_millis(1800));
    }

    #[test]
    fn real_lease_fd_not_inherited_without_request() {
        use std::io::Read;
        use std::os::unix::net::UnixStream;
        let _g = REAL.lock().unwrap_or_else(|p| p.into_inner());
        let (mut node_end, client) = UnixStream::pair().unwrap();
        SystemLauncher
            .launch(&v(&["sh", "-c", "sleep 1 &"]), &[], None)
            .unwrap();
        drop(client);
        node_end
            .set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        let mut b = [0u8; 1];
        assert_eq!(node_end.read(&mut b).unwrap(), 0, "CLOEXEC: closed at once");
    }

    // ---- argument pass-through (Steam %command% for Proton in a container)

    fn steam_cmd() -> Vec<String> {
        v(&[
            "/home/x/.local/share/Steam/steamapps/common/SteamLinuxRuntime_sniper/_v2-entry-point",
            "--verb=waitforexitandrun",
            "--",
            "/home/x/.local/share/Steam/compatibilitytools.d/GE-Proton10-14/proton",
            "waitforexitandrun",
            "/mnt/a b/Mod Organizer 2/ModOrganizer.exe",
        ])
    }

    #[test]
    fn steam_command_vector_is_verbatim_and_options_after_dashdash_are_inert() {
        let mut argv = v(&["--"]);
        argv.extend(steam_cmd());
        let p = parse(&argv, &noenv).unwrap();
        assert_eq!(p.cmd, steam_cmd());
        assert!(!p.no_env && !p.no_inherit_lease && !p.off);
        // without `--`: the first non-dash argument (an absolute path) starts the command
        let p = parse(&steam_cmd(), &noenv).unwrap();
        assert_eq!(p.cmd, steam_cmd());
        // our own flags and every look-alike after the first `--` belong to the command
        let nasty = v(&[
            "game",
            "--profile",
            "x",
            "--name=y",
            "--no-env",
            "--no-inherit-lease",
            "--",
            "--",
            "",
            "ünï cødé ✓",
            "a\nb",
            "-",
            " ",
        ]);
        let mut argv = v(&["--no-env", "--"]);
        argv.extend(nasty.clone());
        let p = parse(&argv, &noenv).unwrap();
        assert!(p.no_env, "flag BEFORE `--` is ours");
        assert!(!p.no_inherit_lease && p.profile.is_none() && p.name.is_none());
        assert_eq!(p.cmd, nasty);
        let mut argv = v(&["--"]);
        argv.extend(nasty.clone());
        let p = parse(&argv, &noenv).unwrap();
        assert!(!p.no_env && !p.no_inherit_lease);
        assert_eq!(p.cmd, nasty);
    }

    #[test]
    fn parse_diagnostic_flags_and_env() {
        let p = parse(&v(&["--no-inherit-lease", "--no-env", "--", "g"]), &noenv).unwrap();
        assert!(p.no_inherit_lease && p.no_env);
        let env = |k: &str| match k {
            "HRTF_LINUX_NO_INHERIT" | "HRTF_LINUX_NO_ENV" => Some("1".to_string()),
            _ => None,
        };
        let p = parse(&v(&["g"]), &env).unwrap();
        assert!(p.no_inherit_lease && p.no_env);
        let env0 = |k: &str| (k != "HRTF_LINUX_LATENCY").then(|| "0".to_string());
        let p = parse(&v(&["g"]), &env0).unwrap();
        assert!(!p.no_inherit_lease && !p.no_env);
        assert!(matches!(
            parse(&v(&["--no-env=1", "g"]), &noenv),
            Err(CliError::Usage(_))
        ));
    }

    fn envf(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |k: &str| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn latency_parse_forms() {
        assert!(!parse(&v(&["g"]), &noenv).unwrap().latency_low);
        assert!(
            parse(&v(&["--latency", "low", "g"]), &noenv)
                .unwrap()
                .latency_low
        );
        assert!(
            parse(&v(&["--latency=low", "--", "g"]), &noenv)
                .unwrap()
                .latency_low
        );
        assert!(
            !parse(&v(&["--latency", "default", "g"]), &noenv)
                .unwrap()
                .latency_low
        );
        // the value is not mistaken for the command (also in log redaction)
        let p = parse(&v(&["--latency", "low", "A=1", "g"]), &noenv).unwrap();
        assert_eq!(p.cmd, v(&["g"]));
        assert_eq!(
            redact_argv(&v(&["--latency", "low", "A=1", "g"]))[2],
            "A=<value hidden>"
        );
        // env fallback, empty = default, flag beats env
        let low = envf(&[("HRTF_LINUX_LATENCY", "low")]);
        assert!(parse(&v(&["g"]), &low).unwrap().latency_low);
        let empty = envf(&[("HRTF_LINUX_LATENCY", "")]);
        assert!(!parse(&v(&["g"]), &empty).unwrap().latency_low);
        assert!(
            !parse(&v(&["--latency=default", "g"]), &low)
                .unwrap()
                .latency_low
        );
        // bad values are usage errors naming the allowed ones
        for argv in [
            v(&["--latency", "fast", "g"]),
            v(&["--latency=", "g"]),
            v(&["--latency"]),
        ] {
            assert!(
                matches!(parse(&argv, &noenv), Err(CliError::Usage(_))),
                "{argv:?}"
            );
        }
        let bad = envf(&[("HRTF_LINUX_LATENCY", "fast")]);
        // a bad ENV value never blocks the launch: default + a warning naming the allowed values
        let p = parse(&v(&["g"]), &bad).unwrap();
        assert!(!p.latency_low);
        let w = p.latency_warning.unwrap();
        assert!(w.contains("fast") && w.contains("default, low"), "{w}");
        // case-insensitive, env and flag
        let up = envf(&[("HRTF_LINUX_LATENCY", "LOW")]);
        let p = parse(&v(&["g"]), &up).unwrap();
        assert!(p.latency_low && p.latency_warning.is_none());
        let cap = envf(&[("HRTF_LINUX_LATENCY", "Default")]);
        assert!(!parse(&v(&["g"]), &cap).unwrap().latency_low);
        assert!(
            parse(&v(&["--latency", "LOW", "g"]), &noenv)
                .unwrap()
                .latency_low
        );
        // the flag with a bad value stays a usage error, even when the env value is bad too
        assert!(matches!(
            parse(&v(&["--latency", "fast", "g"]), &bad),
            Err(CliError::Usage(_))
        ));
        // parent PULSE_PROP captured (non-empty only)
        let pp = envf(&[("PULSE_PROP", "media.role=game")]);
        assert_eq!(
            parse(&v(&["g"]), &pp).unwrap().parent_pulse_prop.as_deref(),
            Some("media.role=game")
        );
        let pe = envf(&[("PULSE_PROP", "")]);
        assert_eq!(parse(&v(&["g"]), &pe).unwrap().parent_pulse_prop, None);
    }

    fn pulse_prop(env: &[(String, String)]) -> Vec<&str> {
        env.iter()
            .filter(|(k, _)| k == "PULSE_PROP")
            .map(|(_, v)| v.as_str())
            .collect()
    }

    #[test]
    fn latency_default_adds_no_pulse_prop() {
        let (mut c, leases) = ctx(vec![Some("running")], true, FakeRun::default());
        let mut l = launcher(&leases, 0);
        let mut p = pr(&["g"]);
        p.parent_pulse_prop = Some("x=1".into());
        c.run_cmd(&p, &setup(), &mut l).unwrap();
        p.off = true;
        c.run_cmd(&p, &setup(), &mut l).unwrap();
        for (_, env, _) in &l.seen {
            assert!(pulse_prop(env).is_empty(), "{env:?}");
        }
    }

    #[test]
    fn latency_low_applies_on_every_path() {
        const LOW: &str = "pulse.min.req=48/48000";
        // leased path
        let (mut c, leases) = ctx(vec![Some("running")], true, FakeRun::default());
        let mut l = launcher(&leases, 0);
        let mut p = pr(&["g"]);
        p.latency_low = true;
        c.run_cmd(&p, &setup(), &mut l).unwrap();
        assert_eq!(pulse_prop(&l.seen[0].1), vec![LOW]);
        assert!(l.seen[0]
            .1
            .contains(&("PIPEWIRE_NODE".into(), "hrtf.sink".into())));
        // lease failure -> plain
        let (mut c, leases) = ctx(vec![Some("running")], false, FakeRun::default());
        let mut l = launcher(&leases, 0);
        c.run_cmd(&p, &setup(), &mut l).unwrap();
        assert_eq!(pulse_prop(&l.seen[0].1), vec![LOW]);
        assert!(!l.seen[0].1.iter().any(|(k, _)| k == "PIPEWIRE_NODE"));
        // HRTF_LINUX_OFF
        let (mut c, leases) = ctx(vec![Some("running")], true, FakeRun::default());
        let mut l = launcher(&leases, 0);
        let mut off = Parsed {
            cmd: p.cmd.clone(),
            latency_low: p.latency_low,
            parent_pulse_prop: p.parent_pulse_prop.clone(),
            ..Default::default()
        };
        off.off = true;
        c.run_cmd(&off, &setup(), &mut l).unwrap();
        assert_eq!(pulse_prop(&l.seen[0].1), vec![LOW]);
        // --no-env: still set, no node hint
        let mut l = launcher(&leases, 0);
        let mut ne = Parsed {
            cmd: p.cmd.clone(),
            latency_low: p.latency_low,
            parent_pulse_prop: p.parent_pulse_prop.clone(),
            ..Default::default()
        };
        ne.no_env = true;
        c.run_cmd(&ne, &setup(), &mut l).unwrap();
        assert_eq!(
            l.seen[0].1,
            vec![("PULSE_PROP".to_string(), LOW.to_string())]
        );
        // merge with the parent's value
        let mut l = launcher(&leases, 0);
        let mut m = Parsed {
            cmd: p.cmd.clone(),
            latency_low: p.latency_low,
            parent_pulse_prop: p.parent_pulse_prop.clone(),
            ..Default::default()
        };
        m.parent_pulse_prop = Some("media.role=game".into());
        c.run_cmd(&m, &setup(), &mut l).unwrap();
        assert_eq!(
            pulse_prop(&l.seen[0].1),
            vec!["media.role=game pulse.min.req=48/48000"]
        );
        // the user's own PULSE_PROP wins (last)
        let mut l = launcher(&leases, 0);
        let mut u = Parsed {
            cmd: m.cmd.clone(),
            latency_low: true,
            parent_pulse_prop: m.parent_pulse_prop.clone(),
            ..Default::default()
        };
        u.assigns = vec![("PULSE_PROP".into(), "x=1".into())];
        c.run_cmd(&u, &setup(), &mut l).unwrap();
        let env = &l.seen[0].1;
        assert_eq!(
            env.last(),
            Some(&("PULSE_PROP".to_string(), "x=1".to_string()))
        );
        let pp: Vec<usize> = (0..env.len())
            .filter(|&i| env[i].0 == "PULSE_PROP")
            .collect();
        assert_eq!(pp.len(), 2);
        assert!(env[pp[0]].1.ends_with(LOW), "ours first: {:?}", env[pp[0]]);
        assert_eq!(env[pp[1]].1, "x=1", "the user's is the last PULSE_PROP");
        let pos = |k: &str| env.iter().position(|(n, _)| n == k).unwrap();
        assert!(pos("PIPEWIRE_NODE") < pp[0] && pos("PULSE_SINK") < pp[0]);
    }

    #[test]
    fn diagnostic_flags_reach_the_launcher() {
        let (mut c, leases) = ctx(vec![Some("running")], true, FakeRun::default());
        let mut l = launcher(&leases, 0);
        let p = Parsed {
            no_inherit_lease: true,
            no_env: true,
            ..pr(&["g"])
        };
        c.run_cmd(&p, &setup(), &mut l).unwrap();
        assert_eq!(l.fds, vec![None], "lease fd withheld");
        assert!(l.seen[0].1.is_empty(), "no env hint");
        assert_eq!(l.seen[0].2, 1, "lease still held by the wrapper meanwhile");
    }

    /// Run `script` (sh -c, `$0` = out file) through the real launcher and return what it wrote.
    fn run_sh(script: &str, args: &[&str], fd: Option<i32>) -> Vec<u8> {
        let out = std::env::temp_dir().join(format!(
            "hrtfctl-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut argv = v(&["sh", "-c", script, out.to_str().unwrap()]);
        argv.extend(v(args));
        assert_eq!(SystemLauncher.launch(&argv, &[], fd).unwrap(), 0);
        let b = std::fs::read(&out).unwrap();
        let _ = std::fs::remove_file(&out);
        b
    }

    #[test]
    fn real_child_gets_arguments_byte_for_byte() {
        let _g = REAL.lock().unwrap_or_else(|p| p.into_inner());
        let mut args: Vec<String> = steam_cmd();
        args.extend(v(&[
            "",
            "ünï cødé ✓",
            "a\nb",
            "-",
            "--",
            "  x  ",
            "$HOME",
            "*",
        ]));
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let b = run_sh("printf '%s\\0' \"$@\" > \"$0\"", &refs, None);
        let got: Vec<String> = b
            .strip_suffix(&[0])
            .unwrap()
            .split(|&c| c == 0)
            .map(|s| String::from_utf8(s.to_vec()).unwrap())
            .collect();
        assert_eq!(got, args);
    }

    fn sig_mask(status: &str, key: &str) -> u64 {
        let l = status.lines().find(|l| l.starts_with(key)).unwrap();
        u64::from_str_radix(l.split_whitespace().nth(1).unwrap(), 16).unwrap()
    }

    #[test]
    fn real_child_signal_state_is_clean() {
        let _g = REAL.lock().unwrap_or_else(|p| p.into_inner());
        // SIGPIPE is ignored in THIS process (Rust runtime); it must not reach the child.
        extern "C" {
            fn signal(sig: i32, handler: usize) -> usize;
        }
        // SAFETY: mimic the Rust runtime's startup state for the test process.
        unsafe { signal(13, 1) };
        let b = run_sh("cat /proc/$$/status > \"$0\"", &[], None);
        let st = String::from_utf8(b).unwrap();
        let ign = sig_mask(&st, "SigIgn");
        let blk = sig_mask(&st, "SigBlk");
        assert_eq!(ign & (1 << 12), 0, "SIGPIPE is SIG_DFL in the child: {st}");
        for s in SIGS {
            assert_eq!(
                ign & (1 << (s - 1)),
                0,
                "signal {s} not ignored in the child"
            );
        }
        assert_eq!(blk, 0, "empty signal mask in the child");
    }

    /// Open fds (number, target) of a child beyond 0..=2, minus the directory handle the
    /// shell's own glob uses.
    fn child_fds(fd: Option<i32>) -> Vec<String> {
        let b = run_sh(
            "for f in /proc/$$/fd/*; do printf '%s ' \"${f##*/}\"; { readlink \"$f\" || echo; }; done > \"$0\"; :",
            &[],
            fd,
        );
        String::from_utf8(b)
            .unwrap()
            .lines()
            .filter(|l| !l.ends_with("/fd") && !l.ends_with(' '))
            .filter(|l| !matches!(l.split(' ').next().unwrap(), "0" | "1" | "2"))
            .map(String::from)
            .collect()
    }

    #[test]
    fn real_child_extra_fds_with_and_without_inherit() {
        use std::os::fd::AsRawFd;
        use std::os::unix::net::UnixStream;
        let _g = REAL.lock().unwrap_or_else(|p| p.into_inner());
        let (_node_end, client) = UnixStream::pair().unwrap();
        let n = client.as_raw_fd();
        let with = child_fds(Some(n));
        let without = child_fds(None);
        eprintln!("extra fds WITH inherit (lease fd {n}): {with:?}");
        eprintln!("extra fds WITHOUT inherit: {without:?}");
        // `without` is whatever the test runner itself leaked (cargo's own pipes); the
        // lease is the ONLY difference.
        let extra: Vec<&String> = with.iter().filter(|f| !without.contains(f)).collect();
        assert_eq!(extra.len(), 1, "{with:?} vs {without:?}");
        assert!(extra[0].starts_with(&format!("{n} socket:")), "{extra:?}");
    }
}
