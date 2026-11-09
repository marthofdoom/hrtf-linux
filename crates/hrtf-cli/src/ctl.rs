//! Control subcommands: `on`, `off`, `toggle`, `status`, `bypass`.
//!
//! All side effects go through the `Runner` (external programs) and `Control` (node socket)
//! traits held in `Ctx`, so the logic is unit-tested with fakes and never touches the real
//! system. Only `Ctx::from_env` (used by `main`) wires the real implementations.

use crate::args::Args;
use crate::json::{self, Val};
use crate::CliError;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_NAME: &str = "hrtf.sink";
pub const DEFAULT_UNIT: &str = "hrtf-linux.service";
const KEY_CONFIGURED: &str = "default.configured.audio.sink";
const KEY_DEFAULT: &str = "default.audio.sink";
const STATE_KEY: &str = "previous_default_sink";

// ---------------------------------------------------------------- traits

pub struct CmdOut {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub trait Runner {
    fn run(&mut self, prog: &str, args: &[&str]) -> Result<CmdOut, String>;
    /// Start a program that outlives us, in its own process group, stdout/stderr appended
    /// to `$XDG_STATE_HOME/hrtf-linux/node.log` (`hrtfctl run` fallback when `systemd-run`
    /// is unavailable). The child is reaped by a helper thread while we live.
    fn spawn_detached(&mut self, _prog: &str, _args: &[&str]) -> Result<(), String> {
        Err("not supported".into())
    }
}

/// A held lease (D-050): dropping it closes our end of the connection.
pub trait Lease {
    /// The lease socket's fd, so a child can inherit it (D-061); `None` for fakes.
    fn raw_fd(&self) -> Option<i32> {
        None
    }
}

impl Lease for UnixStream {
    fn raw_fd(&self) -> Option<i32> {
        use std::os::fd::AsRawFd;
        Some(self.as_raw_fd())
    }
}

pub trait Control {
    fn request(&mut self, socket: &Path, req: &str) -> Result<String, String>;
    /// Open a lease (D-050): the returned value keeps it; dropping it closes the connection.
    /// `Err` containing "exiting" = the node is shutting down (D-061).
    fn lease(&mut self, _socket: &Path) -> Result<Box<dyn Lease>, String> {
        Err("not supported".into())
    }
}

pub struct SystemRunner;

impl Runner for SystemRunner {
    fn run(&mut self, prog: &str, args: &[&str]) -> Result<CmdOut, String> {
        let o = std::process::Command::new(prog)
            .args(args)
            .output()
            .map_err(|e| format!("cannot run {prog}: {e}"))?;
        Ok(CmdOut {
            code: o.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        })
    }

    fn spawn_detached(&mut self, prog: &str, args: &[&str]) -> Result<(), String> {
        use std::os::unix::process::CommandExt;
        use std::process::Stdio;
        let env = |k: &str| std::env::var(k).ok();
        let log_path = state_path_from(env("XDG_STATE_HOME").as_deref(), env("HOME").as_deref())
            .map(|p| p.with_file_name("node.log"))?;
        if let Some(d) = log_path.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .map_err(|e| format!("{}: {e}", log_path.display()))?;
        let log2 = log.try_clone().map_err(|e| e.to_string())?;
        let mut child = std::process::Command::new(prog)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(log2))
            .process_group(0)
            .spawn()
            .map_err(|e| format!("cannot run {prog}: {e}"))?;
        eprintln!(
            "hrtfctl run: node started directly (no systemd-run); its log: {}",
            log_path.display()
        );
        // Reap it if it ends while we are still alive; afterwards init adopts it.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

pub struct SocketControl;

impl Control for SocketControl {
    fn request(&mut self, socket: &Path, req: &str) -> Result<String, String> {
        let t = Some(Duration::from_secs(2));
        let mut s = UnixStream::connect(socket)
            .map_err(|e| format!("cannot connect to {}: {e}", socket.display()))?;
        s.set_read_timeout(t).map_err(|e| e.to_string())?;
        s.set_write_timeout(t).map_err(|e| e.to_string())?;
        s.write_all(format!("{req}\n").as_bytes())
            .map_err(|e| format!("write to {}: {e}", socket.display()))?;
        let mut line = String::new();
        BufReader::new(std::io::Read::take(s, 4096))
            .read_line(&mut line)
            .map_err(|e| format!("read from {}: {e}", socket.display()))?;
        let line = line.trim();
        if line.is_empty() {
            return Err(format!("empty reply from {}", socket.display()));
        }
        Ok(line.to_string())
    }

    fn lease(&mut self, socket: &Path) -> Result<Box<dyn Lease>, String> {
        let t = Some(Duration::from_secs(2));
        let mut s = UnixStream::connect(socket)
            .map_err(|e| format!("cannot connect to {}: {e}", socket.display()))?;
        s.set_read_timeout(t).map_err(|e| e.to_string())?;
        s.set_write_timeout(t).map_err(|e| e.to_string())?;
        s.write_all(b"lease\n")
            .map_err(|e| format!("write to {}: {e}", socket.display()))?;
        // Byte-wise read: no buffering, the connection stays open and owned by `s`.
        let mut line = Vec::new();
        let mut b = [0u8; 1];
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while line.last() != Some(&b'\n') {
            if line.len() >= 4096 || std::time::Instant::now() >= deadline {
                return Err("no complete reply from the node".into());
            }
            match std::io::Read::read(&mut s, &mut b) {
                Ok(1) => line.push(b[0]),
                Ok(_) => return Err("node closed the connection".into()),
                Err(e) => return Err(format!("read from {}: {e}", socket.display())),
            }
        }
        let reply = String::from_utf8_lossy(&line).trim().to_string();
        if reply != "ok lease" {
            return Err(reply);
        }
        let _ = s.set_read_timeout(None);
        Ok(Box::new(s))
    }
}

// ---------------------------------------------------------------- paths

extern "C" {
    fn getuid() -> u32;
}

pub fn socket_path_from(xdg_runtime: Option<&str>, uid: u32, name: &str) -> PathBuf {
    match xdg_runtime.filter(|s| !s.is_empty()) {
        Some(d) => PathBuf::from(d)
            .join("hrtf-linux")
            .join(format!("{name}.sock")),
        None => PathBuf::from(format!("/tmp/hrtf-linux-{uid}")).join(format!("{name}.sock")),
    }
}

pub fn state_path_from(xdg_state: Option<&str>, home: Option<&str>) -> Result<PathBuf, String> {
    if let Some(d) = xdg_state.filter(|s| !s.is_empty()) {
        return Ok(PathBuf::from(d).join("hrtf-linux").join("state.json"));
    }
    match home.filter(|s| !s.is_empty()) {
        Some(h) => Ok(PathBuf::from(h).join(".local/state/hrtf-linux/state.json")),
        None => Err("neither XDG_STATE_HOME nor HOME is set".into()),
    }
}

// ---------------------------------------------------------------- state file

/// Read `previous_default_sink` (missing file / absent / null key = None).
pub fn read_state(path: &Path) -> Result<Option<String>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read state {}: {e}", path.display())),
    };
    let obj =
        json::parse(&text).map_err(|e| format!("corrupt state file {}: {e}", path.display()))?;
    match json::get(&obj, STATE_KEY) {
        Some(Val::Str(s)) if !s.is_empty() => Ok(Some(s.clone())),
        Some(Val::Str(_)) | Some(Val::Null) | None => Ok(None),
        Some(_) => Err(format!(
            "corrupt state file {}: bad {STATE_KEY}",
            path.display()
        )),
    }
}

/// Atomically write the state (tmp file + rename); `None` removes the key.
pub fn write_state(path: &Path, previous: Option<&str>) -> Result<(), String> {
    let obj: json::Obj = previous
        .map(|p| vec![(STATE_KEY.to_string(), Val::Str(p.to_string()))])
        .unwrap_or_default();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, json::write(&obj) + "\n")
        .map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot rename {} -> {}: {e}", tmp.display(), path.display())
    })
}

// ---------------------------------------------------------------- pw-metadata parsing

/// Extract the sink name from `pw-metadata` output, e.g.
/// `update: id:0 key:'default.configured.audio.sink' value:'{"name":"x"}' type:'Spa:String:JSON'`.
pub fn parse_pw_metadata_sink(stdout: &str) -> Option<String> {
    for line in stdout.lines() {
        let Some(i) = line.find("value:'") else {
            continue;
        };
        let rest = &line[i + "value:'".len()..];
        let Some(end) = rest.rfind("' type:").or_else(|| rest.rfind('\'')) else {
            continue;
        };
        if let Ok(obj) = json::parse(&rest[..end]) {
            if let Some(Val::Str(n)) = json::get(&obj, "name") {
                if !n.is_empty() {
                    return Some(n.clone());
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------- context

pub struct Ctx<R: Runner, C: Control> {
    pub runner: R,
    pub control: C,
    pub state_path: PathBuf,
    pub socket_path: PathBuf,
    pub name: String,
    pub unit: String,
    /// Node-wait polling: `poll_attempts` pings, `poll_interval` apart.
    pub poll_attempts: u32,
    pub poll_interval: Duration,
    /// Print messages to stdout/stderr as they are produced.
    pub echo: bool,
    /// Every message produced (also when `echo` is off).
    pub out: Vec<String>,
}

impl Ctx<SystemRunner, SocketControl> {
    pub fn from_env(name: Option<&str>, unit: Option<&str>) -> Result<Self, CliError> {
        let name = name.unwrap_or(DEFAULT_NAME).to_string();
        let env = |k: &str| std::env::var(k).ok();
        let socket_path = socket_path_from(
            env("XDG_RUNTIME_DIR").as_deref(),
            // SAFETY: getuid has no preconditions and cannot fail.
            unsafe { getuid() },
            &name,
        );
        let state_path = state_path_from(env("XDG_STATE_HOME").as_deref(), env("HOME").as_deref())
            .map_err(CliError::Fail)?;
        Ok(Ctx {
            runner: SystemRunner,
            control: SocketControl,
            state_path,
            socket_path,
            name,
            unit: unit.unwrap_or(DEFAULT_UNIT).to_string(),
            poll_attempts: 50,
            poll_interval: Duration::from_millis(100),
            echo: true,
            out: Vec::new(),
        })
    }
}

impl<R: Runner, C: Control> Ctx<R, C> {
    fn say(&mut self, s: String) {
        if self.echo {
            println!("{s}");
        }
        self.out.push(s);
    }

    fn warn(&mut self, s: String) {
        let s = format!("WARNING: {s}");
        if self.echo {
            eprintln!("{s}");
        }
        self.out.push(s);
    }

    fn run(&mut self, prog: &str, args: &[&str]) -> Result<CmdOut, CliError> {
        self.runner.run(prog, args).map_err(CliError::Fail)
    }

    /// Run a command that must exit 0.
    fn run_ok(&mut self, prog: &str, args: &[&str]) -> Result<CmdOut, CliError> {
        let o = self.run(prog, args)?;
        if o.code != 0 {
            return Err(CliError::Fail(format!(
                "`{prog} {}` failed (exit {}): {}",
                args.join(" "),
                o.code,
                o.stderr.trim()
            )));
        }
        Ok(o)
    }

    fn systemctl(&mut self, verb: &str) -> Result<CmdOut, CliError> {
        let unit = self.unit.clone();
        self.run("systemctl", &["--user", verb, &unit])
    }

    fn service_active(&mut self) -> Result<bool, CliError> {
        Ok(self.systemctl("is-active")?.code == 0)
    }

    fn read_default_sink(&mut self) -> Result<Option<String>, CliError> {
        for key in [KEY_CONFIGURED, KEY_DEFAULT] {
            let o = self.run("pw-metadata", &["0", key])?;
            if o.code != 0 {
                continue;
            }
            if let Some(n) = parse_pw_metadata_sink(&o.stdout) {
                return Ok(Some(n));
            }
        }
        Ok(None)
    }

    fn set_default_sink(&mut self, sink: &str) -> Result<(), CliError> {
        let val = format!("{{ \"name\": {} }}", json::quote(sink));
        self.run_ok(
            "pw-metadata",
            &["0", KEY_CONFIGURED, &val, "Spa:String:JSON"],
        )?;
        Ok(())
    }

    fn clear_default_sink(&mut self) -> Result<(), CliError> {
        self.run_ok("pw-metadata", &["-d", "0", KEY_CONFIGURED])?;
        Ok(())
    }

    /// State for `on`/`off`/`status`: a corrupt file must not block them (best effort,
    /// loud warning; `off` rewrites the file).
    fn read_state_lenient(&mut self) -> Option<String> {
        match read_state(&self.state_path) {
            Ok(v) => v,
            Err(e) => {
                self.warn(format!(
                    "{e}; treating the previous default sink as unknown (delete the file to silence this)"
                ));
                None
            }
        }
    }

    fn write_state(&self, prev: Option<&str>) -> Result<(), CliError> {
        write_state(&self.state_path, prev).map_err(CliError::Fail)
    }

    fn wait_for_node(&mut self) -> bool {
        for i in 0..self.poll_attempts {
            if i > 0 {
                std::thread::sleep(self.poll_interval);
            }
            if let Ok(r) = self.control.request(&self.socket_path, "ping") {
                if r.trim() == "pong" {
                    return true;
                }
            }
        }
        false
    }

    // ------------------------------------------------------------ commands

    pub fn on(&mut self) -> Result<bool, CliError> {
        // A node already answering on our socket while the service is not active is a
        // `hrtfctl run` node (D-050): it exits when its game ends, so making it the default
        // sink would leave the system with a vanishing default. Refuse, change nothing.
        if self
            .control
            .request(&self.socket_path, "ping")
            .is_ok_and(|r| r.trim() == "pong")
            && !self.service_active()?
        {
            return Err(CliError::Fail(format!(
                "a node named '{}' is already running on {} but {} is not active: it was \
                 probably started by `hrtfctl run` and stops itself when its game ends. Not \
                 making it the default sink. Wait for it to exit, or use `--name` for a \
                 different node; default sink left unchanged",
                self.name,
                self.socket_path.display(),
                self.unit
            )));
        }
        let current = self.read_default_sink()?;
        let mut previous = self.read_state_lenient();
        // Record the current default unless it is already us; an unknown current
        // default (None) must not erase a previously recorded one. Written BEFORE the
        // service starts: the node's `--target @previous` reads it at start-up.
        if let Some(c) = current.filter(|c| *c != self.name) {
            self.write_state(Some(&c))?;
            previous = Some(c);
        }

        let o = self.systemctl("start")?;
        if o.code != 0 {
            return Err(CliError::Fail(format!(
                "systemctl --user start {} failed (exit {}): {}",
                self.unit,
                o.code,
                o.stderr.trim()
            )));
        }

        if !self.wait_for_node() {
            return Err(CliError::Fail(format!(
                "node '{}' did not answer ping on {} within {} ms; default sink left unchanged",
                self.name,
                self.socket_path.display(),
                self.poll_interval.as_millis() * u128::from(self.poll_attempts.saturating_sub(1))
            )));
        }

        let name = self.name.clone();
        self.set_default_sink(&name)?;
        self.say(format!(
            "previous default sink: {}",
            previous.as_deref().unwrap_or("(none)")
        ));
        self.say(format!("default sink is now: {name}"));
        Ok(true)
    }

    pub fn off(&mut self) -> Result<bool, CliError> {
        let previous = self.read_state_lenient();
        let current = self.read_default_sink()?;
        let ours = match current.as_deref() {
            None => true,
            Some(c) => c == self.name,
        };
        if ours {
            match previous.as_deref().filter(|p| *p != self.name) {
                Some(p) => {
                    self.set_default_sink(p)?;
                    self.say(format!("default sink restored to: {p}"));
                }
                None => {
                    self.clear_default_sink()?;
                    self.warn(
                        "no previous default sink recorded; cleared the configured default, \
                         the session manager will choose one"
                            .into(),
                    );
                }
            }
        } else {
            self.say(format!(
                "default sink is '{}' (not '{}'); leaving it alone",
                current.as_deref().unwrap_or(""),
                self.name
            ));
        }

        let o = self.systemctl("stop")?;
        if o.code != 0 {
            return Err(CliError::Fail(format!(
                "systemctl --user stop {} failed (exit {}): {}",
                self.unit,
                o.code,
                o.stderr.trim()
            )));
        }
        self.write_state(None)?;
        self.say(format!("stopped {}", self.unit));
        Ok(true)
    }

    pub fn toggle(&mut self) -> Result<bool, CliError> {
        if self.service_active()? {
            self.off()
        } else {
            self.on()
        }
    }

    pub fn status(&mut self, as_json: bool) -> Result<bool, CliError> {
        let active = self.service_active()?;
        let default = self.read_default_sink()?;
        let previous = self.read_state_lenient();
        let (node, node_err): (Option<json::Obj>, Option<String>) =
            match self.control.request(&self.socket_path, "status") {
                Ok(r) => match json::parse(&r) {
                    Ok(o) => (Some(o), None),
                    Err(e) => (None, Some(format!("bad status reply: {e}"))),
                },
                Err(e) => (None, Some(e)),
            };
        let reachable = node.is_some();
        let fatal = node
            .as_ref()
            .and_then(|o| json::get(o, "fatal"))
            .is_some_and(|v| match v {
                Val::Bool(b) => *b,
                Val::Null => false,
                Val::Num(n) => n.parse::<f64>().map(|x| x != 0.0).unwrap_or(true),
                Val::Str(s) => !matches!(s.as_str(), "" | "none" | "false" | "0"),
            });

        let opt = |o: &Option<String>| o.clone().map(Val::Str).unwrap_or(Val::Null);
        let mut rows: json::Obj = vec![
            ("service_active".into(), Val::Bool(active)),
            ("default_sink".into(), opt(&default)),
            ("previous_default_sink".into(), opt(&previous)),
            ("node_reachable".into(), Val::Bool(reachable)),
        ];
        if as_json {
            for (k, v) in node.iter().flatten() {
                rows.push((format!("node_{k}"), v.clone()));
            }
            self.say(json::write(&rows));
        } else {
            for (k, v) in node.iter().flatten() {
                rows.push((k.clone(), v.clone()));
            }
            for (k, v) in &rows {
                let h = match v {
                    Val::Null => "(none)".to_string(),
                    v => v.human(),
                };
                self.say(format!("{k}: {h}"));
            }
            if let Some(e) = node_err {
                self.say(format!("node_error: {e}"));
            }
        }
        // The node's own view of its PipeWire connection (D-062); absent = older node.
        let pw_lost = node
            .as_ref()
            .and_then(|o| json::get(o, "pipewire"))
            .is_some_and(|v| !matches!(v, Val::Str(s) if s == "connected"));
        Ok(active && reachable && !fatal && !pw_lost)
    }

    pub fn bypass(&mut self, arg: &str) -> Result<bool, CliError> {
        if !matches!(arg, "on" | "off" | "toggle") {
            return Err(CliError::Usage(format!(
                "bypass needs on|off|toggle, got '{arg}'"
            )));
        }
        let reply = self
            .control
            .request(&self.socket_path, &format!("bypass {arg}"))
            .map_err(|e| CliError::Fail(format!("node unreachable: {e}")))?;
        if reply.starts_with("error:") {
            return Err(CliError::Fail(reply));
        }
        self.say(reply);
        Ok(true)
    }
}

// ---------------------------------------------------------------- entry points

const COMMON: &[&str] = &["name", "unit"];

fn ctx_for(a: &Args) -> Result<Ctx<SystemRunner, SocketControl>, CliError> {
    Ctx::from_env(a.get("name"), a.get("unit"))
}

fn no_positional(a: &Args) -> Result<(), CliError> {
    match a.positional.first() {
        Some(p) => Err(CliError::Usage(format!("unexpected argument '{p}'"))),
        None => Ok(()),
    }
}

pub fn run_on(argv: &[String]) -> Result<bool, CliError> {
    let a = Args::parse(argv, COMMON)?;
    no_positional(&a)?;
    ctx_for(&a)?.on()
}

pub fn run_off(argv: &[String]) -> Result<bool, CliError> {
    let a = Args::parse(argv, COMMON)?;
    no_positional(&a)?;
    ctx_for(&a)?.off()
}

pub fn run_toggle(argv: &[String]) -> Result<bool, CliError> {
    let a = Args::parse(argv, COMMON)?;
    no_positional(&a)?;
    ctx_for(&a)?.toggle()
}

pub fn run_status(argv: &[String]) -> Result<bool, CliError> {
    let as_json = argv.iter().any(|s| s == "--json");
    let rest: Vec<String> = argv.iter().filter(|s| *s != "--json").cloned().collect();
    let a = Args::parse(&rest, COMMON)?;
    no_positional(&a)?;
    ctx_for(&a)?.status(as_json)
}

pub fn run_bypass(argv: &[String]) -> Result<bool, CliError> {
    let a = Args::parse(argv, &["name"])?;
    let [arg] = a.positional.as_slice() else {
        return Err(CliError::Usage(
            "bypass needs exactly one of on|off|toggle".into(),
        ));
    };
    if !matches!(arg.as_str(), "on" | "off" | "toggle") {
        return Err(CliError::Usage(format!(
            "bypass needs on|off|toggle, got '{arg}'"
        )));
    }
    ctx_for(&a)?.bypass(arg)
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[derive(Default)]
    struct FakeRunner {
        calls: Vec<Vec<String>>,
        script: Vec<(String, VecDeque<Result<CmdOut, String>>)>,
    }

    fn out(code: i32, stdout: &str, stderr: &str) -> CmdOut {
        CmdOut {
            code,
            stdout: stdout.into(),
            stderr: stderr.into(),
        }
    }

    impl FakeRunner {
        fn on(mut self, key: &str, code: i32, stdout: &str, stderr: &str) -> Self {
            self.script
                .push((key.into(), VecDeque::from([Ok(out(code, stdout, stderr))])));
            self
        }
        fn pos(&self, key: &str) -> Option<usize> {
            self.calls.iter().position(|c| c.join(" ") == key)
        }
    }

    impl Runner for FakeRunner {
        fn run(&mut self, prog: &str, args: &[&str]) -> Result<CmdOut, String> {
            let mut call = vec![prog.to_string()];
            call.extend(args.iter().map(|s| s.to_string()));
            let key = call.join(" ");
            self.calls.push(call);
            for (k, q) in &mut self.script {
                if *k == key {
                    if q.len() > 1 {
                        return q.pop_front().unwrap();
                    }
                    return match q.front().unwrap() {
                        Ok(o) => Ok(out(o.code, &o.stdout, &o.stderr)),
                        Err(e) => Err(e.clone()),
                    };
                }
            }
            Ok(out(0, "", ""))
        }
    }

    struct FakeControl {
        reqs: Vec<String>,
        /// reply per call index; last repeats. `None` = unreachable.
        replies: Vec<Option<String>>,
    }

    impl FakeControl {
        fn new(replies: &[Option<&str>]) -> Self {
            FakeControl {
                reqs: vec![],
                replies: replies.iter().map(|r| r.map(String::from)).collect(),
            }
        }
    }

    impl Control for FakeControl {
        fn request(&mut self, _socket: &Path, req: &str) -> Result<String, String> {
            let i = self.reqs.len().min(self.replies.len() - 1);
            self.reqs.push(req.to_string());
            self.replies[i].clone().ok_or_else(|| "refused".to_string())
        }
    }

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let p = std::env::temp_dir().join(format!(
                "hrtfctl-test-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::SeqCst)
            ));
            std::fs::create_dir_all(&p).unwrap();
            TempDir(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const CFG: &str = "pw-metadata 0 default.configured.audio.sink";
    const DEF: &str = "pw-metadata 0 default.audio.sink";
    const SET_ARGS: [&str; 5] = [
        "pw-metadata",
        "0",
        "default.configured.audio.sink",
        "{ \"name\": \"hrtf.sink\" }",
        "Spa:String:JSON",
    ];

    fn md(name: &str) -> String {
        format!(
            "Found \"default\" metadata 31\nupdate: id:0 key:'default.configured.audio.sink' \
             value:'{{\"name\":\"{name}\"}}' type:'Spa:String:JSON'\n"
        )
    }

    fn ctx(td: &TempDir, runner: FakeRunner, control: FakeControl) -> Ctx<FakeRunner, FakeControl> {
        Ctx {
            runner,
            control,
            state_path: td.0.join("st/hrtf-linux/state.json"),
            socket_path: td.0.join("hrtf.sink.sock"),
            name: "hrtf.sink".into(),
            unit: "hrtf-linux.service".into(),
            poll_attempts: 3,
            poll_interval: Duration::ZERO,
            echo: false,
            out: vec![],
        }
    }

    fn calls(c: &Ctx<FakeRunner, FakeControl>) -> Vec<String> {
        c.runner.calls.iter().map(|c| c.join(" ")).collect()
    }

    #[test]
    fn on_saves_previous_starts_waits_sets() {
        let td = TempDir::new();
        let r = FakeRunner::default().on(CFG, 0, &md("alsa.out"), "");
        let mut c = ctx(&td, r, FakeControl::new(&[None, None, Some("pong")]));
        assert!(c.on().unwrap());
        let expected: Vec<Vec<String>> = vec![
            vec!["pw-metadata", "0", "default.configured.audio.sink"],
            vec!["systemctl", "--user", "start", "hrtf-linux.service"],
            SET_ARGS.to_vec(),
        ]
        .into_iter()
        .map(|v| v.into_iter().map(String::from).collect())
        .collect();
        assert_eq!(c.runner.calls, expected);
        assert_eq!(c.control.reqs, ["ping", "ping", "ping"]);
        assert_eq!(
            read_state(&c.state_path).unwrap().as_deref(),
            Some("alsa.out")
        );
        assert!(c.out.iter().any(|l| l.contains("alsa.out")));
    }

    #[test]
    fn on_when_already_default_keeps_state() {
        let td = TempDir::new();
        let r = FakeRunner::default().on(CFG, 0, &md("hrtf.sink"), "");
        let mut c = ctx(&td, r, FakeControl::new(&[Some("pong")]));
        write_state(&c.state_path, Some("alsa.out")).unwrap();
        assert!(c.on().unwrap());
        assert_eq!(
            read_state(&c.state_path).unwrap().as_deref(),
            Some("alsa.out")
        );
        assert!(c.runner.pos(&SET_ARGS.join(" ")).is_some());
    }

    #[test]
    fn on_start_failure_no_default_change() {
        let td = TempDir::new();
        let r = FakeRunner::default().on(CFG, 0, &md("alsa.out"), "").on(
            "systemctl --user start hrtf-linux.service",
            5,
            "",
            "unit not found",
        );
        let mut c = ctx(&td, r, FakeControl::new(&[Some("pong")]));
        match c.on() {
            Err(CliError::Fail(m)) => assert!(m.contains("unit not found")),
            _ => panic!("expected Fail"),
        }
        assert!(c.runner.pos(&SET_ARGS.join(" ")).is_none());
        assert_eq!(c.control.reqs, ["ping"], "only the pre-check ping");
    }

    #[test]
    fn on_node_timeout_no_default_change() {
        let td = TempDir::new();
        let r = FakeRunner::default().on(CFG, 0, &md("alsa.out"), "");
        let mut c = ctx(&td, r, FakeControl::new(&[None]));
        assert!(matches!(c.on(), Err(CliError::Fail(_))));
        assert_eq!(c.control.reqs.len(), 4, "pre-check + 3 waits");
        assert!(c.runner.pos(&SET_ARGS.join(" ")).is_none());
    }

    #[test]
    fn on_refuses_a_foreign_node_with_our_name() {
        let td = TempDir::new();
        let r = FakeRunner::default().on(CFG, 0, &md("alsa.out"), "").on(
            "systemctl --user is-active hrtf-linux.service",
            3,
            "inactive",
            "",
        );
        let mut c = ctx(&td, r, FakeControl::new(&[Some("pong")]));
        match c.on() {
            Err(CliError::Fail(m)) => assert!(m.contains("hrtfctl run"), "{m}"),
            _ => panic!("expected refusal"),
        }
        assert!(c.runner.pos(&SET_ARGS.join(" ")).is_none());
        assert!(c
            .runner
            .pos("systemctl --user start hrtf-linux.service")
            .is_none());
        assert!(
            read_state(&c.state_path).unwrap().is_none(),
            "nothing recorded"
        );
    }

    #[test]
    fn off_with_corrupt_state_still_restores_and_stops() {
        let td = TempDir::new();
        let r = FakeRunner::default().on(CFG, 0, &md("hrtf.sink"), "");
        let mut c = ctx(&td, r, FakeControl::new(&[None]));
        std::fs::create_dir_all(c.state_path.parent().unwrap()).unwrap();
        std::fs::write(&c.state_path, "{not json").unwrap();
        assert!(c.off().unwrap());
        assert!(c
            .out
            .iter()
            .any(|l| l.contains("WARNING") && l.contains("corrupt")));
        assert!(c
            .runner
            .pos("pw-metadata -d 0 default.configured.audio.sink")
            .is_some());
        assert!(c
            .runner
            .pos("systemctl --user stop hrtf-linux.service")
            .is_some());
        assert!(
            read_state(&c.state_path).unwrap().is_none(),
            "file rewritten clean"
        );
    }

    #[test]
    fn off_restores_then_stops() {
        let td = TempDir::new();
        let r = FakeRunner::default().on(CFG, 0, &md("hrtf.sink"), "");
        let mut c = ctx(&td, r, FakeControl::new(&[None]));
        write_state(&c.state_path, Some("alsa.out")).unwrap();
        assert!(c.off().unwrap());
        let set = c
            .runner
            .pos(
                "pw-metadata 0 default.configured.audio.sink { \"name\": \"alsa.out\" } Spa:String:JSON",
            )
            .expect("restore call");
        let stop = c
            .runner
            .pos("systemctl --user stop hrtf-linux.service")
            .expect("stop call");
        assert!(set < stop);
        assert_eq!(read_state(&c.state_path).unwrap(), None);
    }

    #[test]
    fn off_without_previous_clears_and_warns() {
        let td = TempDir::new();
        let r = FakeRunner::default().on(CFG, 0, &md("hrtf.sink"), "");
        let mut c = ctx(&td, r, FakeControl::new(&[None]));
        assert!(c.off().unwrap());
        let clr = c
            .runner
            .pos("pw-metadata -d 0 default.configured.audio.sink")
            .expect("clear call");
        let stop = c
            .runner
            .pos("systemctl --user stop hrtf-linux.service")
            .unwrap();
        assert!(clr < stop);
        assert!(c.out.iter().any(|l| l.starts_with("WARNING:")));
    }

    #[test]
    fn off_when_user_changed_default_leaves_it() {
        let td = TempDir::new();
        let r = FakeRunner::default().on(CFG, 0, &md("other.sink"), "");
        let mut c = ctx(&td, r, FakeControl::new(&[None]));
        write_state(&c.state_path, Some("alsa.out")).unwrap();
        assert!(c.off().unwrap());
        assert!(!calls(&c).iter().any(|l| l.starts_with("pw-metadata")
            && l.contains("Spa:String:JSON")
            || l.contains(" -d ")));
        assert!(c
            .runner
            .pos("systemctl --user stop hrtf-linux.service")
            .is_some());
        assert!(c.out.iter().any(|l| l.contains("leaving it alone")));
        assert_eq!(read_state(&c.state_path).unwrap(), None);
    }

    #[test]
    fn off_stop_failure_fails_and_keeps_state() {
        let td = TempDir::new();
        let r = FakeRunner::default().on(CFG, 0, &md("hrtf.sink"), "").on(
            "systemctl --user stop hrtf-linux.service",
            1,
            "",
            "boom",
        );
        let mut c = ctx(&td, r, FakeControl::new(&[None]));
        write_state(&c.state_path, Some("alsa.out")).unwrap();
        assert!(matches!(c.off(), Err(CliError::Fail(_))));
        assert_eq!(
            read_state(&c.state_path).unwrap().as_deref(),
            Some("alsa.out")
        );
    }

    #[test]
    fn toggle_both_branches() {
        let td = TempDir::new();
        let r = FakeRunner::default()
            .on(
                "systemctl --user is-active hrtf-linux.service",
                0,
                "active\n",
                "",
            )
            .on(CFG, 0, &md("hrtf.sink"), "");
        let mut c = ctx(&td, r, FakeControl::new(&[None]));
        c.toggle().unwrap();
        assert!(c
            .runner
            .pos("systemctl --user stop hrtf-linux.service")
            .is_some());
        assert!(c
            .runner
            .pos("systemctl --user start hrtf-linux.service")
            .is_none());

        let td = TempDir::new();
        let r = FakeRunner::default()
            .on(
                "systemctl --user is-active hrtf-linux.service",
                3,
                "inactive\n",
                "",
            )
            .on(CFG, 0, &md("alsa.out"), "");
        let mut c = ctx(&td, r, FakeControl::new(&[None, Some("pong")]));
        c.toggle().unwrap();
        assert!(c
            .runner
            .pos("systemctl --user start hrtf-linux.service")
            .is_some());
        assert!(c
            .runner
            .pos("systemctl --user stop hrtf-linux.service")
            .is_none());
    }

    const NODE: &str = r#"{"state":"running","bypass":false,"fatal":false,"rate":48000,"latency_ms":2.67,"layout":"stereo"}"#;

    fn status_ctx(td: &TempDir, active: i32, node: Option<&str>) -> Ctx<FakeRunner, FakeControl> {
        let r = FakeRunner::default()
            .on(
                "systemctl --user is-active hrtf-linux.service",
                active,
                "",
                "",
            )
            .on(CFG, 0, &md("hrtf.sink"), "");
        let c = ctx(td, r, FakeControl::new(&[node]));
        write_state(&c.state_path, Some("alsa.out")).unwrap();
        c
    }

    #[test]
    fn status_human_reachable() {
        let td = TempDir::new();
        let mut c = status_ctx(&td, 0, Some(NODE));
        assert!(c.status(false).unwrap());
        assert_eq!(
            c.out,
            [
                "service_active: true",
                "default_sink: hrtf.sink",
                "previous_default_sink: alsa.out",
                "node_reachable: true",
                "state: running",
                "bypass: false",
                "fatal: false",
                "rate: 48000",
                "latency_ms: 2.67",
                "layout: stereo",
            ]
        );
        assert_eq!(c.control.reqs, ["status"]);
    }

    #[test]
    fn status_json_reachable() {
        let td = TempDir::new();
        let mut c = status_ctx(&td, 0, Some(NODE));
        assert!(c.status(true).unwrap());
        assert_eq!(c.out.len(), 1);
        let o = json::parse(&c.out[0]).unwrap();
        assert_eq!(json::get(&o, "service_active"), Some(&Val::Bool(true)));
        assert_eq!(json::get(&o, "node_reachable"), Some(&Val::Bool(true)));
        assert_eq!(
            json::get(&o, "previous_default_sink"),
            Some(&Val::Str("alsa.out".into()))
        );
        assert_eq!(json::get(&o, "node_rate"), Some(&Val::Num("48000".into())));
        assert_eq!(
            json::get(&o, "node_state"),
            Some(&Val::Str("running".into()))
        );
    }

    #[test]
    fn status_lost_pipewire_connection_is_unhealthy() {
        let td = TempDir::new();
        let lost = r#"{"state":"running","pipewire":"lost","fatal":false}"#;
        let mut c = status_ctx(&td, 0, Some(lost));
        assert!(!c.status(false).unwrap());
        assert!(c.out.iter().any(|l| l == "pipewire: lost"));
        let ok = r#"{"state":"running","pipewire":"connected","fatal":false}"#;
        let mut c = status_ctx(&td, 0, Some(ok));
        assert!(c.status(false).unwrap());
    }

    #[test]
    fn status_unreachable_and_exit_rule() {
        let td = TempDir::new();
        let mut c = status_ctx(&td, 0, None);
        assert!(!c.status(false).unwrap());
        assert!(c.out.iter().any(|l| l == "node_reachable: false"));

        let td = TempDir::new();
        let mut c = status_ctx(&td, 0, None);
        assert!(!c.status(true).unwrap());
        let o = json::parse(&c.out[0]).unwrap();
        assert_eq!(json::get(&o, "node_reachable"), Some(&Val::Bool(false)));

        // service inactive
        let td = TempDir::new();
        let mut c = status_ctx(&td, 3, Some(NODE));
        assert!(!c.status(false).unwrap());

        // fatal
        let td = TempDir::new();
        let fatal = NODE.replace("\"fatal\":false", "\"fatal\":true");
        let mut c = status_ctx(&td, 0, Some(&fatal));
        assert!(!c.status(false).unwrap());
    }

    #[test]
    fn bypass_ok_error_unreachable_bad() {
        let td = TempDir::new();
        let mut c = ctx(
            &td,
            FakeRunner::default(),
            FakeControl::new(&[Some("ok bypass on")]),
        );
        assert!(c.bypass("on").unwrap());
        assert_eq!(c.control.reqs, ["bypass on"]);
        assert_eq!(c.out, ["ok bypass on"]);

        let mut c = ctx(
            &td,
            FakeRunner::default(),
            FakeControl::new(&[Some("error: nope")]),
        );
        match c.bypass("toggle") {
            Err(CliError::Fail(m)) => assert_eq!(m, "error: nope"),
            _ => panic!("expected Fail"),
        }

        let mut c = ctx(&td, FakeRunner::default(), FakeControl::new(&[None]));
        assert!(matches!(c.bypass("off"), Err(CliError::Fail(_))));

        let mut c = ctx(&td, FakeRunner::default(), FakeControl::new(&[Some("ok")]));
        assert!(matches!(c.bypass("maybe"), Err(CliError::Usage(_))));
        assert!(c.control.reqs.is_empty());
    }

    #[test]
    fn pw_metadata_parsing() {
        assert_eq!(
            parse_pw_metadata_sink(&md("alsa_output.usb-X.analog-stereo")).as_deref(),
            Some("alsa_output.usb-X.analog-stereo")
        );
        assert_eq!(
            parse_pw_metadata_sink("Found \"default\" metadata 31\n"),
            None
        );
        assert_eq!(parse_pw_metadata_sink(""), None);
        assert_eq!(
            parse_pw_metadata_sink(
                "update: id:0 key:'k' value:'{\"name\": oops' type:'Spa:String:JSON'"
            ),
            None
        );
        assert_eq!(
            parse_pw_metadata_sink("update: id:0 key:'k' value:'{}' type:'Spa:String:JSON'"),
            None
        );
    }

    #[test]
    fn default_sink_fallback_and_absent() {
        let td = TempDir::new();
        let r = FakeRunner::default()
            .on(CFG, 0, "Found \"default\" metadata 31\n", "")
            .on(DEF, 0, &md("fallback.sink"), "");
        let mut c = ctx(&td, r, FakeControl::new(&[None]));
        assert_eq!(
            c.read_default_sink().unwrap().as_deref(),
            Some("fallback.sink")
        );
        assert_eq!(calls(&c), [CFG, DEF]);

        let mut c = ctx(&td, FakeRunner::default(), FakeControl::new(&[None]));
        assert_eq!(c.read_default_sink().unwrap(), None);
    }

    #[test]
    fn state_roundtrip_and_paths() {
        let td = TempDir::new();
        let p = td.0.join("a/b/state.json");
        assert_eq!(read_state(&p).unwrap(), None);
        write_state(&p, Some("sink \"x\" \\ y")).unwrap();
        assert_eq!(read_state(&p).unwrap().as_deref(), Some("sink \"x\" \\ y"));
        assert!(!td.0.join("a/b/state.json.tmp").exists());
        write_state(&p, None).unwrap();
        assert_eq!(read_state(&p).unwrap(), None);
        std::fs::write(&p, "{\"previous_default_sink\":null}").unwrap();
        assert_eq!(read_state(&p).unwrap(), None);
        std::fs::write(&p, "garbage").unwrap();
        assert!(read_state(&p).is_err());

        assert_eq!(
            socket_path_from(Some("/run/user/1000"), 1000, "hrtf.sink"),
            PathBuf::from("/run/user/1000/hrtf-linux/hrtf.sink.sock")
        );
        assert_eq!(
            socket_path_from(None, 1000, "n"),
            PathBuf::from("/tmp/hrtf-linux-1000/n.sock")
        );
        assert_eq!(
            state_path_from(Some("/s"), Some("/h")).unwrap(),
            PathBuf::from("/s/hrtf-linux/state.json")
        );
        assert_eq!(
            state_path_from(None, Some("/h")).unwrap(),
            PathBuf::from("/h/.local/state/hrtf-linux/state.json")
        );
        assert!(state_path_from(None, None).is_err());
    }
}
