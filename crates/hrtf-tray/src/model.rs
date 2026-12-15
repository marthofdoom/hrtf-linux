// SPDX-License-Identifier: MIT
//! Pure logic of the tray: status JSON -> view model -> menu model, command and terminal selection.
//! No D-Bus, no display, no process spawning here, so every function is unit-testable.

use std::path::{Path, PathBuf};

// ------------------------------------------------------------------ flat JSON (what `hrtfctl status --json` prints)

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    /// A nested array/object: skipped (hrtfctl's status object is flat).
    Other,
}

struct P<'a> {
    b: &'a [u8],
    i: usize,
}

impl P<'_> {
    fn ws(&mut self) {
        while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        if self.b.get(self.i) == Some(&c) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn lit(&mut self, s: &str) -> bool {
        if self.b[self.i..].starts_with(s.as_bytes()) {
            self.i += s.len();
            true
        } else {
            false
        }
    }
    fn string(&mut self) -> Option<String> {
        if !self.eat(b'"') {
            return None;
        }
        let mut out: Vec<u8> = Vec::new();
        loop {
            let c = *self.b.get(self.i)?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).ok(),
                b'\\' => {
                    let e = *self.b.get(self.i)?;
                    self.i += 1;
                    match e {
                        b'"' | b'\\' | b'/' => out.push(e),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let hex = self.b.get(self.i..self.i + 4)?;
                            self.i += 4;
                            let n = u32::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
                            let ch = char::from_u32(n).unwrap_or('\u{fffd}');
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                        }
                        _ => return None,
                    }
                }
                _ => out.push(c),
            }
        }
    }
    fn skip_nested(&mut self) -> Option<()> {
        let mut depth = 0usize;
        loop {
            let c = *self.b.get(self.i)?;
            match c {
                b'"' => {
                    self.string()?;
                    continue;
                }
                b'{' | b'[' => depth += 1,
                b'}' | b']' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        self.i += 1;
                        return Some(());
                    }
                }
                _ => {}
            }
            self.i += 1;
        }
    }
    fn value(&mut self) -> Option<Json> {
        self.ws();
        match *self.b.get(self.i)? {
            b'"' => self.string().map(Json::Str),
            b'{' | b'[' => self.skip_nested().map(|_| Json::Other),
            b't' if self.lit("true") => Some(Json::Bool(true)),
            b'f' if self.lit("false") => Some(Json::Bool(false)),
            b'n' if self.lit("null") => Some(Json::Null),
            _ => {
                let s = self.i;
                while self.i < self.b.len()
                    && !matches!(self.b[self.i], b',' | b'}' | b' ' | b'\n' | b'\r' | b'\t')
                {
                    self.i += 1;
                }
                let t = std::str::from_utf8(&self.b[s..self.i]).ok()?;
                t.parse::<f64>()
                    .ok()
                    .filter(|x| x.is_finite())
                    .map(Json::Num)
            }
        }
    }
}

/// Parse one flat JSON object into key/value pairs. Err = not a JSON object (with a short reason).
pub fn parse_flat_json(text: &str) -> Result<Vec<(String, Json)>, String> {
    let mut p = P {
        b: text.as_bytes(),
        i: 0,
    };
    if !p.eat(b'{') {
        return Err("not a JSON object".into());
    }
    let mut out = Vec::new();
    if p.eat(b'}') {
        return Ok(out);
    }
    loop {
        let k = p.string().ok_or("bad key")?;
        if !p.eat(b':') {
            return Err("missing ':'".into());
        }
        let v = p.value().ok_or_else(|| format!("bad value for '{k}'"))?;
        out.push((k, v));
        if p.eat(b',') {
            continue;
        }
        if p.eat(b'}') {
            return Ok(out);
        }
        return Err("expected ',' or '}'".into());
    }
}

fn get<'a>(o: &'a [(String, Json)], k: &str) -> Option<&'a Json> {
    o.iter().find(|(n, _)| n == k).map(|(_, v)| v)
}

// ------------------------------------------------------------------ view model

/// The node's own `state` field (hrtf-pw status JSON), plus `fatal` / `exiting`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeState {
    Running,
    Bypass,
    /// Engine not yet built / format not negotiated.
    Starting,
    /// Core fault latched: the node passes audio through unprocessed.
    Fatal,
    /// The lease set is closed: the node is shutting down.
    Exiting,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    /// The systemd --user unit hrtf-linux.service is active (what `hrtfctl on/off` controls).
    pub service_active: bool,
    /// The node answers on its control socket (also true for a per-game `hrtfctl run` node).
    pub node_reachable: bool,
    pub node: NodeState,
    pub bypass: bool,
    pub games: u32,
    pub pipewire_ok: bool,
    /// The node's sink is the system default output (so ALL system audio goes through it).
    pub default_is_hrtf: bool,
    /// `[node] layout = "auto"` (D-250): what the node currently takes its input for
    /// (`stereo`, `5.1`, `7.1`; the node's `detected` status key). None for a fixed layout.
    pub detected: Option<&'static str>,
    /// A fixed surround `[node] layout` (`5.1` / `7.1`, the node's `layout_mode` key); None for stereo, auto, or unknown.
    pub fixed_surround: Option<&'static str>,
}

/// What the running node renders its input as; drives the icon colour and badge (D-257).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Stereo upmix (also: auto layout while idle, and anything unknown: never claims surround).
    Stereo,
    Surround51,
    Surround71,
    /// RESERVED: true spatial / object input. No node reports it today (wire value `spatial` of the
    /// `detected` status key); the state and icon exist so a later node can, nothing here infers it.
    Spatial,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Stereo => "stereo upmix",
            Mode::Surround51 => "5.1 surround",
            Mode::Surround71 => "7.1 surround",
            Mode::Spatial => "true spatial",
        }
    }
}

/// Auto layout: what the node reports it detected; fixed 5.1 / 7.1 layout: that layout; otherwise stereo.
pub fn mode(s: &Status) -> Mode {
    match s.detected.or(s.fixed_surround) {
        Some("5.1") => Mode::Surround51,
        Some("7.1") => Mode::Surround71,
        Some("spatial") => Mode::Spatial,
        _ => Mode::Stereo,
    }
}

impl Status {
    /// Node answers but the unit is not active: a `hrtfctl run` node. `hrtfctl on` refuses in this state.
    pub fn per_game(&self) -> bool {
        self.node_reachable && !self.service_active
    }
}

/// `None` = hrtfctl missing or its output unusable.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub status: Option<Status>,
}

impl View {
    pub fn unavailable() -> View {
        View { status: None }
    }
}

/// Turn the stdout of `hrtfctl status --json` into a Status. The exit code is deliberately not an input:
/// hrtfctl exits non-zero for an unhealthy-but-readable state.
/// Keys (ctl.rs `status`): service_active, default_sink, previous_default_sink, node_reachable, and when the node
/// answers `node_<key>` for its own status keys (state, bypass, fatal, name, pipewire, exiting, leases, ...).
pub fn parse_status(stdout: &str) -> Result<Status, String> {
    let o = parse_flat_json(stdout.trim())?;
    let b = |k: &str| match get(&o, k) {
        Some(Json::Bool(v)) => Some(*v),
        _ => None,
    };
    let service_active = b("service_active").ok_or("no service_active in status")?;
    let node_reachable = b("node_reachable").ok_or("no node_reachable in status")?;
    let bypass = b("node_bypass").unwrap_or(false);
    let fatal = match get(&o, "node_fatal") {
        Some(Json::Bool(v)) => *v,
        Some(Json::Num(n)) => *n != 0.0,
        Some(Json::Str(s)) => !matches!(s.as_str(), "" | "none" | "false" | "0"),
        _ => false,
    };
    let exiting = b("node_exiting").unwrap_or(false);
    let st = match get(&o, "node_state") {
        Some(Json::Str(s)) => s.as_str(),
        _ => "",
    };
    // Worst first: a latched fault outranks everything.
    let node = if fatal || st == "fatal" {
        NodeState::Fatal
    } else if exiting {
        NodeState::Exiting
    } else if st == "starting" {
        NodeState::Starting
    } else if bypass || st == "bypass" {
        NodeState::Bypass
    } else {
        NodeState::Running
    };
    let games = match get(&o, "node_leases") {
        Some(Json::Num(n)) if *n >= 0.0 && *n < 1e9 => *n as u32,
        _ => 0,
    };
    let pipewire_ok = match get(&o, "node_pipewire") {
        Some(Json::Str(s)) => s == "connected",
        _ => true, // absent = older node or node not running
    };
    let sink_name = match get(&o, "node_name") {
        Some(Json::Str(s)) if !s.is_empty() => s.as_str(),
        _ => "hrtf.sink",
    };
    let default_is_hrtf = matches!(get(&o, "default_sink"), Some(Json::Str(d)) if d == sink_name);
    let detected = match get(&o, "node_detected") {
        Some(Json::Str(s)) => ["stereo", "5.1", "7.1", "spatial"]
            .into_iter()
            .find(|n| n == s),
        _ => None,
    };
    let fixed_surround = match get(&o, "node_layout_mode") {
        Some(Json::Str(s)) => ["5.1", "7.1"].into_iter().find(|n| n == s),
        _ => None,
    };
    Ok(Status {
        service_active,
        node_reachable,
        node,
        bypass,
        games,
        pipewire_ok,
        default_is_hrtf,
        detected,
        fixed_surround,
    })
}

pub fn games_text(n: u32) -> String {
    match n {
        0 => "no games".into(),
        1 => "1 game".into(),
        n => format!("{n} games"),
    }
}

pub fn header(v: &View) -> String {
    let Some(s) = &v.status else {
        return "hrtfctl unavailable".into();
    };
    if !s.node_reachable {
        return if s.service_active {
            "HRTF: starting (node not reachable)".into()
        } else {
            "HRTF: off".into()
        };
    }
    let sys = if s.default_is_hrtf {
        " - system output"
    } else {
        ""
    };
    match s.node {
        NodeState::Fatal => format!("HRTF: FAULT - unprocessed passthrough, restart it{sys}"),
        _ if !s.pipewire_ok => format!("HRTF: node lost its PipeWire connection{sys}"),
        NodeState::Exiting => format!("HRTF: exiting{sys}"),
        NodeState::Starting => format!("HRTF: starting (engine not ready){sys}"),
        NodeState::Running | NodeState::Bypass => format!(
            "HRTF: on{} - bypass {} - {}{}{sys}",
            if s.per_game() { " (per-game)" } else { "" },
            if s.bypass || s.node == NodeState::Bypass {
                "on"
            } else {
                "off"
            },
            games_text(s.games),
            // Auto layout: what the input is currently rendered as; fixed surround layout: that layout.
            match (s.detected, s.fixed_surround) {
                (Some("stereo"), _) => " - input stereo (upmix)".into(),
                (Some("spatial"), _) => " - input true spatial".into(),
                (Some(d), _) => format!(" - input {d} surround"),
                (None, Some(l)) => format!(" - layout {l} surround (fixed)"),
                (None, None) => String::new(),
            }
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconState {
    /// Running, stereo upmix: blue (also auto layout while idle / unknown).
    On,
    /// Running, 5.1 input: green + badge "5".
    Surround51,
    /// Running, 7.1 input: purple + badge "7".
    Surround71,
    /// Running, true spatial input: magenta + badge "3D". Reserved, see [`Mode::Spatial`].
    Spatial,
    Off,
    Bypass,
    /// Fault or lost PipeWire: never shown as green "on".
    Error,
}

impl IconState {
    /// Names of the installed SVGs (launcher / documentation); the tray itself sends rendered pixmaps.
    #[allow(dead_code)]
    pub fn icon_name(self) -> &'static str {
        match self {
            // The surround states have no SVG of their own: the launcher only ever shows "on".
            IconState::On | IconState::Surround51 | IconState::Surround71 | IconState::Spatial => {
                "hrtf-linux-on"
            }
            IconState::Off => "hrtf-linux-off",
            IconState::Bypass => "hrtf-linux-bypass",
            IconState::Error => "hrtf-linux-error",
        }
    }
}

pub fn icon_state(v: &View) -> IconState {
    match &v.status {
        Some(s) if s.node_reachable => match s.node {
            NodeState::Fatal => IconState::Error,
            _ if !s.pipewire_ok => IconState::Error,
            NodeState::Exiting | NodeState::Starting => IconState::Off,
            NodeState::Bypass => IconState::Bypass,
            NodeState::Running if s.bypass => IconState::Bypass,
            NodeState::Running => match mode(s) {
                Mode::Stereo => IconState::On,
                Mode::Surround51 => IconState::Surround51,
                Mode::Surround71 => IconState::Surround71,
                Mode::Spatial => IconState::Spatial,
            },
        },
        _ => IconState::Off,
    }
}

/// (title, description) for the tooltip.
pub fn tooltip(v: &View) -> (String, String) {
    let mut d = header(v);
    if let Some(s) = &v.status {
        if matches!(
            icon_state(v),
            IconState::On | IconState::Surround51 | IconState::Surround71 | IconState::Spatial
        ) {
            d.push_str(&format!("\nRendering: {}", mode(s).label()));
        }
        if s.default_is_hrtf {
            d.push_str("\nhrtf.sink is the default output: all system audio is rendered. Disable HRTF switches the default output back to the previous one (hrtfctl off).");
        } else if s.per_game() {
            d.push_str("\nA per-game node is running (started by `hrtfctl run`); Enable HRTF is unavailable until it exits.");
        } else if s.node_reachable {
            d.push_str("\nhrtf.sink is not the default output (per-game or manual routing).");
        }
    }
    ("hrtf-linux".into(), d)
}

// ------------------------------------------------------------------ menu model

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Enable,
    Disable,
    SetBypass(bool),
    Fit,
    OpenConfig,
    OpenGuide,
    DismissError,
    Quit,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Header(String),
    Separator,
    Button {
        label: String,
        enabled: bool,
        action: Action,
    },
    Check {
        label: String,
        checked: bool,
        enabled: bool,
        on_toggle: Action,
    },
    /// Disabled text line (last error). Already underscore-escaped for the menu.
    Note(String),
}

/// dbusmenu labels treat `_` as a mnemonic marker; a literal underscore is written `__`.
pub fn escape_label(s: &str) -> String {
    s.replace('_', "__")
}

pub fn build_menu(v: &View, last_error: Option<&str>, guide_available: bool) -> Vec<Item> {
    let mut m = vec![Item::Header(escape_label(&header(v))), Item::Separator];
    let st = v.status.as_ref();
    let (toggle_label, toggle_enabled, toggle_action) = match st {
        None => (
            "Enable HRTF (make it the default output)",
            false,
            Action::Enable,
        ),
        // hrtf.sink is the default output: always offer the way out, even if the unit is not active.
        Some(s) if s.default_is_hrtf => ("Disable HRTF", true, Action::Disable),
        Some(s) if s.per_game() => (
            "Enable HRTF (unavailable: a per-game node is running)",
            false,
            Action::Enable,
        ),
        Some(s) if s.service_active => ("Disable HRTF", true, Action::Disable),
        Some(_) => (
            "Enable HRTF (make it the default output)",
            true,
            Action::Enable,
        ),
    };
    m.push(Item::Button {
        label: toggle_label.into(),
        enabled: toggle_enabled,
        action: toggle_action,
    });
    let bypass_checked = st.is_some_and(|s| s.bypass || s.node == NodeState::Bypass);
    m.push(Item::Check {
        label: "Bypass (A/B)".into(),
        checked: bypass_checked,
        enabled: st.is_some_and(|s| s.node_reachable),
        on_toggle: Action::SetBypass(!bypass_checked),
    });
    m.push(Item::Separator);
    let fit_blocked = st.is_some_and(|s| s.default_is_hrtf && s.node_reachable);
    m.push(Item::Button {
        label: if fit_blocked {
            "Run calibration (turn HRTF off first)".into()
        } else {
            "Run calibration (hrtfctl fit)...".into()
        },
        enabled: st.is_some() && !fit_blocked,
        action: Action::Fit,
    });
    m.push(Item::Button {
        label: "Open config".into(),
        enabled: true,
        action: Action::OpenConfig,
    });
    m.push(Item::Button {
        label: "Open guide".into(),
        enabled: guide_available,
        action: Action::OpenGuide,
    });
    if let Some(e) = last_error {
        m.push(Item::Separator);
        m.push(Item::Note(escape_label(&format!(
            "Last error: {}",
            first_line(e, 100)
        ))));
        m.push(Item::Button {
            label: "Dismiss error".into(),
            enabled: true,
            action: Action::DismissError,
        });
    }
    m.push(Item::Separator);
    m.push(Item::Button {
        label: "Quit tray".into(),
        enabled: true,
        action: Action::Quit,
    });
    m
}

fn first_line(s: &str, max: usize) -> String {
    let l = s
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    if l.chars().count() > max {
        let cut: String = l.chars().take(max).collect();
        format!("{cut}...")
    } else {
        l.to_string()
    }
}

// ------------------------------------------------------------------ commands

/// hrtfctl arguments for actions that are plain hrtfctl calls.
pub fn hrtfctl_args(a: Action) -> Option<Vec<&'static str>> {
    match a {
        Action::Enable => Some(vec!["on"]),
        Action::Disable => Some(vec!["off"]),
        Action::SetBypass(true) => Some(vec!["bypass", "on"]),
        Action::SetBypass(false) => Some(vec!["bypass", "off"]),
        _ => None,
    }
}

/// Human text for a failed hrtfctl call: stderr first, else stdout, else the exit status. Never empty.
pub fn failure_text(what: &str, exit: Option<i32>, stderr: &str, stdout: &str) -> String {
    let body = [stderr, stdout]
        .iter()
        .map(|s| s.trim())
        .find(|s| !s.is_empty())
        .map(|s| {
            let t: Vec<&str> = s.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
            t.join(" / ")
        });
    let code = match exit {
        Some(c) => format!("exit {c}"),
        None => "killed by signal".into(),
    };
    let mut text = match body {
        Some(b) => format!("{what} failed ({code}): {b}"),
        None => format!("{what} failed ({code}), no output"),
    };
    if text.chars().count() > 400 {
        text = text.chars().take(400).collect::<String>() + "...";
    }
    text
}

// ------------------------------------------------------------------ lookup of files and programs

/// hrtfctl: next to the tray binary, then ~/.local/bin, then PATH.
pub fn find_hrtfctl(
    exe_dir: Option<&Path>,
    home: Option<&Path>,
    path_var: &str,
    is_file: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = Vec::new();
    if let Some(d) = exe_dir {
        cands.push(d.join("hrtfctl"));
    }
    if let Some(h) = home {
        cands.push(h.join(".local/bin/hrtfctl"));
    }
    cands.extend(
        path_var
            .split(':')
            .filter(|s| !s.is_empty())
            .map(|d| Path::new(d).join("hrtfctl")),
    );
    cands.into_iter().find(|c| is_file(c))
}

/// Installed guide: <exe dir>/../share/hrtf-linux/docs/USING.md, then ~/.local/share/hrtf-linux/docs/USING.md.
pub fn find_guide(
    exe_dir: Option<&Path>,
    home: Option<&Path>,
    is_file: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = Vec::new();
    if let Some(d) = exe_dir {
        cands.push(d.join("../share/hrtf-linux/docs/USING.md"));
    }
    if let Some(h) = home {
        cands.push(h.join(".local/share/hrtf-linux/docs/USING.md"));
    }
    cands.into_iter().find(|c| is_file(c))
}

pub fn config_path(xdg_config_home: Option<&str>, home: Option<&Path>) -> Option<PathBuf> {
    let base = match xdg_config_home {
        Some(x) if x.starts_with('/') => PathBuf::from(x),
        _ => home?.join(".config"),
    };
    Some(base.join("hrtf-linux/hrtf.toml"))
}

pub const TERMINALS: [&str; 4] = [
    "konsole",
    "xdg-terminal-exec",
    "x-terminal-emulator",
    "xterm",
];

pub fn choose_terminal(available: &dyn Fn(&str) -> bool) -> Option<&'static str> {
    TERMINALS.iter().copied().find(|t| available(t))
}

/// argv (program first) that runs `hrtfctl fit` in terminal `term` and keeps the window open at the end.
pub fn terminal_argv(term: &str, hrtfctl: &Path) -> Vec<String> {
    let script = "\"$0\" fit; rc=$?; echo; printf 'hrtfctl fit finished (exit %s). Press Enter to close. ' \"$rc\"; read _";
    let inner = [
        "sh".to_string(),
        "-c".into(),
        script.into(),
        hrtfctl.display().to_string(),
    ];
    let mut v = vec![term.to_string()];
    // xdg-terminal-exec takes the command directly; the others use -e.
    if term != "xdg-terminal-exec" {
        v.push("-e".into());
    }
    v.extend(inner);
    v
}

// ------------------------------------------------------------------ misc policy

/// Poll every 2 s while the menu was opened or the state changed within this window, else back off.
pub const ACTIVE_WINDOW_SECS: u64 = 30;
pub const POLL_FAST_SECS: u64 = 2;
pub const POLL_SLOW_SECS: u64 = 10;

pub fn poll_interval(since_active_secs: u64) -> u64 {
    if since_active_secs < ACTIVE_WINDOW_SECS {
        POLL_FAST_SECS
    } else {
        POLL_SLOW_SECS
    }
}

/// `x-terminal-emulator` is an alternatives symlink; only trust `-e sh -c ...` if it resolves to one of these.
pub fn x_terminal_target_ok(canonical_file_name: &str) -> bool {
    matches!(canonical_file_name, "konsole" | "xterm" | "uxterm")
}

/// The autostart entry the installer writes (for `--uninstall-hint`).
pub fn autostart_path(xdg_config_home: Option<&str>, home: Option<&Path>) -> Option<PathBuf> {
    let base = match xdg_config_home {
        Some(x) if x.starts_with('/') => PathBuf::from(x),
        _ => home?.join(".config"),
    };
    Some(base.join("autostart/hrtf-linux-tray.desktop"))
}

/// Keep retrying to reach the StatusNotifierWatcher for this long at startup.
pub const WATCHER_RETRY_SECS: u64 = 60;

pub fn should_retry_watcher(elapsed_secs: u64) -> bool {
    elapsed_secs < WATCHER_RETRY_SECS
}

// ------------------------------------------------------------------ icon rendering (no theme lookup)

/// Sizes sent to the panel; it picks the closest and scales little.
pub const ICON_SIZES: [i32; 4] = [16, 22, 32, 48];

/// (headphone colour, status-dot colour) per state. Mid-tones, plus a dark halo, so it reads on light and dark panels.
pub fn icon_colors(s: IconState) -> ((u8, u8, u8), (u8, u8, u8)) {
    match s {
        IconState::On => ((0x3d, 0xae, 0xe9), (0x2e, 0xc0, 0x4a)),
        // Badge states: the second colour is the badge text (white), there is no status dot.
        IconState::Surround51 => ((0x2e, 0xc0, 0x4a), (0xff, 0xff, 0xff)),
        IconState::Surround71 => ((0x9a, 0x5c, 0xe6), (0xff, 0xff, 0xff)),
        IconState::Spatial => ((0xe8, 0x4a, 0xd6), (0xff, 0xff, 0xff)),
        IconState::Off => ((0x9a, 0x9a, 0x9a), (0x70, 0x70, 0x70)),
        IconState::Bypass => ((0xe0, 0x8a, 0x1e), (0xe0, 0x8a, 0x1e)),
        IconState::Error => ((0xe0, 0x3a, 0x4a), (0xe0, 0x3a, 0x4a)),
    }
}

/// Signed distance (unit square coordinates, negative inside) of the headphone glyph: headband arc + two ear cups.
fn headphone_sd(x: f32, y: f32) -> f32 {
    let (cx, cy, r, t) = (0.5f32, 0.52f32, 0.33f32, 0.10f32);
    // headband: upper half ring, straight down to the cups
    let band = if y < cy {
        (((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - r).abs() - t / 2.0
    } else {
        ((x - cx).abs() - r).abs().max(y - 0.62) - t / 2.0
    };
    // ear cups: rounded boxes
    let cup = |x0: f32, x1: f32| {
        let (hx, hy, rad) = ((x1 - x0) / 2.0, 0.17f32, 0.06f32);
        let (qx, qy) = (
            (x - (x0 + x1) / 2.0).abs() - hx + rad,
            (y - 0.70).abs() - hy + rad,
        );
        (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - rad
    };
    band.min(cup(0.08, 0.27)).min(cup(0.73, 0.92))
}

fn dot_sd(x: f32, y: f32) -> f32 {
    ((x - 0.5).powi(2) + (y - 0.74).powi(2)).sqrt() - 0.115
}

/// Badge text per state: 5x7 digits for one character, 3x5 glyphs for "3D" (rows top to bottom, `#` = set).
pub fn badge_rows(s: IconState) -> Option<&'static [&'static str]> {
    match s {
        IconState::Surround51 => Some(&[
            "#####", "#....", "####.", "....#", "....#", "#...#", ".###.",
        ]),
        IconState::Surround71 => Some(&[
            "#####", "....#", "...#.", "..#..", ".#...", ".#...", ".#...",
        ]),
        IconState::Spatial => Some(&["###.##.", "..#.#.#", ".##.#.#", "..#.#.#", "###.##."]),
        _ => None,
    }
}

/// Where the badge sits in an `n` px icon: (left, top, cell size in px). Whole pixels, so the 16 px digits stay crisp;
/// centred between the ear cups.
pub fn badge_origin(s: IconState, n: i32) -> Option<(i32, i32, i32)> {
    let rows = badge_rows(s)?;
    let c = (n / 16).max(1);
    let (w, h) = (rows[0].len() as i32 * c, rows.len() as i32 * c);
    Some((
        (n - w + 1) / 2,
        (0.70 * n as f32 - h as f32 / 2.0).round() as i32,
        c,
    ))
}

/// 2 = badge text, 1 = its dark outline (one cell around the text), 0 = not badge.
fn badge_at(s: IconState, n: i32, px: i32, py: i32) -> u8 {
    let (Some(rows), Some((x0, y0, c))) = (badge_rows(s), badge_origin(s, n)) else {
        return 0;
    };
    let set = |cx: i32, cy: i32| {
        cy >= 0
            && cx >= 0
            && rows
                .get(cy as usize)
                .and_then(|r| r.as_bytes().get(cx as usize))
                == Some(&b'#')
    };
    let (cx, cy) = ((px - x0).div_euclid(c), (py - y0).div_euclid(c));
    if set(cx, cy) {
        return 2;
    }
    // outline: any text pixel within one outline width (1 px at 16/22, else half a cell rounded up)
    let o = (c + 1) / 2;
    for dy in -o..=o {
        for dx in -o..=o {
            if set((px + dx - x0).div_euclid(c), (py + dy - y0).div_euclid(c)) {
                return 1;
            }
        }
    }
    0
}

/// ARGB32 (bytes a, r, g, b = network order, as StatusNotifierItem pixmaps want), `n` x `n`, 4x4 supersampled.
/// States with a badge ([`badge_rows`]) carry it instead of the status dot.
pub fn render_icon(s: IconState, n: i32) -> Vec<u8> {
    let (phones, dot) = icon_colors(s);
    let has_badge = badge_rows(s).is_some();
    let halo = 0.045f32; // dark outline width (unit coords)
    let ss = 4;
    let mut out = Vec::with_capacity((n * n * 4) as usize);
    for py in 0..n {
        for px in 0..n {
            match badge_at(s, n, px, py) {
                2 => {
                    out.extend_from_slice(&[255, dot.0, dot.1, dot.2]);
                    continue;
                }
                1 => {
                    out.extend_from_slice(&[255, 24, 24, 24]);
                    continue;
                }
                _ => {}
            }
            let (mut cg, mut cd, mut ch) = (0.0f32, 0.0f32, 0.0f32);
            for sy in 0..ss {
                for sx in 0..ss {
                    let x = (px as f32 + (sx as f32 + 0.5) / ss as f32) / n as f32;
                    let y = (py as f32 + (sy as f32 + 0.5) / ss as f32) / n as f32;
                    let g = headphone_sd(x, y);
                    let d = if has_badge { 1.0 } else { dot_sd(x, y) };
                    if d < 0.0 {
                        cd += 1.0;
                    } else if g < 0.0 {
                        cg += 1.0;
                    }
                    if g < halo || d < halo {
                        ch += 1.0;
                    }
                }
            }
            let k = (ss * ss) as f32;
            let (ag, ad, ah) = (cg / k, cd / k, 0.55 * ch / k);
            // composite dot over phones over halo (premultiplied accumulation)
            let col = |p: u8, q: u8| p as f32 * ag + q as f32 * ad;
            let top_a = ag + ad;
            let a = top_a + ah * (1.0 - top_a);
            let halo_c = 24.0;
            let rgb = |p: u8, q: u8| {
                if a <= 0.0 {
                    0
                } else {
                    ((col(p, q) + halo_c * ah * (1.0 - top_a)) / a)
                        .round()
                        .clamp(0.0, 255.0) as u8
                }
            };
            out.extend_from_slice(&[
                (a * 255.0).round().clamp(0.0, 255.0) as u8,
                rgb(phones.0, dot.0),
                rgb(phones.1, dot.1),
                rgb(phones.2, dot.2),
            ]);
        }
    }
    out
}

/// All sizes for one state: (width, height, ARGB32 bytes).
pub fn icon_pixmaps(s: IconState) -> Vec<(i32, i32, Vec<u8>)> {
    ICON_SIZES
        .iter()
        .map(|&n| (n, n, render_icon(s, n)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Shapes built from ctl.rs `status(true)`: service_active, default_sink, previous_default_sink, node_reachable,
    // then node_<key> for every key of the node's status object (hrtf-pw main.rs StatusCtx::json).
    const ON: &str = r#"{"service_active":true,"default_sink":"hrtf.sink","previous_default_sink":"Eitr 2","node_reachable":true,"node_name":"hrtf.sink","node_state":"running","node_bypass":false,"node_fatal":false,"node_pipewire":"connected","node_exiting":false,"node_leases":1,"node_x":{"a":[1,2,"}"]}}"#;

    fn st(j: &str) -> View {
        View {
            status: Some(parse_status(j).unwrap()),
        }
    }

    #[test]
    fn parses_real_shape() {
        let s = parse_status(ON).unwrap();
        assert_eq!(
            s,
            Status {
                service_active: true,
                node_reachable: true,
                node: NodeState::Running,
                bypass: false,
                games: 1,
                pipewire_ok: true,
                default_is_hrtf: true,
                detected: None,
                fixed_surround: None
            }
        );
    }

    /// Auto layout (D-250): the node's `detected` key shows in the status header.
    #[test]
    fn auto_layout_shows_the_detected_input() {
        let with = |d: &str| {
            let j = ON.replacen('{', &format!("{{\"node_detected\":\"{d}\","), 1);
            View {
                status: Some(parse_status(&j).unwrap()),
            }
        };
        assert_eq!(with("5.1").status.as_ref().unwrap().detected, Some("5.1"));
        let h = header(&with("5.1"));
        assert!(
            h.starts_with("HRTF: on - bypass off - 1 game - input 5.1"),
            "{h}"
        );
        assert!(header(&with("stereo")).contains(" - input stereo"));
        // Fixed layout (empty) or an unknown value: nothing added.
        assert!(!header(&with("")).contains("input"));
        assert!(!header(&with("quad")).contains("input"));
        assert_eq!(parse_status(ON).unwrap().detected, None);
    }

    #[test]
    fn fatal_node_is_never_green() {
        let v = st(&ON
            .replace("\"node_fatal\":false", "\"node_fatal\":true")
            .replace("running", "fatal"));
        assert!(header(&v).contains("FAULT"));
        assert_eq!(icon_state(&v), IconState::Error);
        // fatal flag alone (state still says running) is enough
        let v2 = st(&ON.replace("\"node_fatal\":false", "\"node_fatal\":true"));
        assert_eq!(icon_state(&v2), IconState::Error);
        // fatal outranks bypass
        let v3 = st(&ON
            .replace("\"node_fatal\":false", "\"node_fatal\":true")
            .replace("\"node_bypass\":false", "\"node_bypass\":true"));
        assert_eq!(icon_state(&v3), IconState::Error);
    }

    #[test]
    fn starting_and_exiting_nodes() {
        let v = st(&ON.replace("running", "starting"));
        assert!(header(&v).starts_with("HRTF: starting (engine"));
        assert_eq!(icon_state(&v), IconState::Off);
        let v = st(&ON.replace("\"node_exiting\":false", "\"node_exiting\":true"));
        assert_eq!(header(&v), "HRTF: exiting - system output");
        assert_eq!(icon_state(&v), IconState::Off);
    }

    #[test]
    fn absent_node_and_inactive_unit() {
        let v = st(
            r#"{"service_active":false,"default_sink":"Eitr 2","previous_default_sink":null,"node_reachable":false}"#,
        );
        assert_eq!(header(&v), "HRTF: off");
        assert_eq!(icon_state(&v), IconState::Off);
        let v = st(r#"{"service_active":true,"default_sink":"Eitr 2","node_reachable":false}"#);
        assert_eq!(header(&v), "HRTF: starting (node not reachable)");
    }

    #[test]
    fn per_game_node_agrees_header_and_buttons() {
        let j = ON
            .replace("\"service_active\":true", "\"service_active\":false")
            .replace(
                "\"default_sink\":\"hrtf.sink\"",
                "\"default_sink\":\"Eitr 2\"",
            );
        let v = st(&j);
        assert_eq!(header(&v), "HRTF: on (per-game) - bypass off - 1 game");
        let m = build_menu(&v, None, true);
        let enable = m.iter().find_map(|i| match i {
            Item::Button {
                label,
                enabled,
                action: Action::Enable,
            } => Some((label.clone(), *enabled)),
            _ => None,
        });
        let (label, enabled) = enable.unwrap();
        assert!(!enabled && label.contains("per-game"));
        assert!(!m.iter().any(|i| matches!(
            i,
            Item::Button {
                action: Action::Disable,
                ..
            }
        )));
        assert!(tooltip(&v).1.contains("Enable HRTF is unavailable"));
        assert!(matches!(
            btn(&m, "Bypass (A/B)"),
            Item::Check { enabled: true, .. }
        ));
    }

    #[test]
    fn default_output_is_visible_and_blocks_fit() {
        let v = st(ON);
        assert!(header(&v).ends_with("- system output"));
        assert!(tooltip(&v).1.contains("all system audio"));
        let m = build_menu(&v, None, true);
        assert!(matches!(
            btn(&m, "Run calibration (turn HRTF off first)"),
            Item::Button {
                enabled: false,
                action: Action::Fit,
                ..
            }
        ));
        assert!(matches!(
            btn(&m, "Disable HRTF"),
            Item::Button {
                enabled: true,
                action: Action::Disable,
                ..
            }
        ));
        // not default: calibration allowed, no "system output"
        let j = ON.replace(
            "\"default_sink\":\"hrtf.sink\"",
            "\"default_sink\":\"Eitr 2\"",
        );
        let v = st(&j);
        assert!(!header(&v).contains("system output"));
        let m = build_menu(&v, None, true);
        assert!(matches!(
            btn(&m, "Run calibration (hrtfctl fit)..."),
            Item::Button { enabled: true, .. }
        ));
    }

    #[test]
    fn custom_node_name_is_compared_to_default_sink() {
        let j = ON.replace("\"node_name\":\"hrtf.sink\"", "\"node_name\":\"mine\"");
        assert!(!parse_status(&j).unwrap().default_is_hrtf);
        assert!(
            parse_status(&j.replace(
                "\"default_sink\":\"hrtf.sink\"",
                "\"default_sink\":\"mine\""
            ))
            .unwrap()
            .default_is_hrtf
        );
    }

    #[test]
    fn flat_json_escapes_and_nested() {
        let o = parse_flat_json(r#"{"node_name":"a\"b\u00e9","node_x":{"a":[1,2,"}"]}}"#).unwrap();
        assert_eq!(get(&o, "node_name"), Some(&Json::Str("a\"b\u{e9}".into())));
        assert_eq!(get(&o, "node_x"), Some(&Json::Other));
    }

    #[test]
    fn json_rejects_garbage() {
        assert!(parse_flat_json("").is_err());
        assert!(parse_flat_json("[1]").is_err());
        assert!(parse_flat_json("{\"a\":}").is_err());
        assert!(parse_flat_json("{\"a\":1").is_err());
        assert!(parse_flat_json("{\"a\":\"unterminated}").is_err());
        assert!(parse_status("{}").is_err());
        assert!(parse_status("error: pipewire unreachable").is_err());
    }

    #[test]
    fn service_off_node_gone() {
        let s = parse_status(r#"{"service_active":false,"node_reachable":false}"#).unwrap();
        let v = View { status: Some(s) };
        assert_eq!(header(&v), "HRTF: off");
        assert_eq!(icon_state(&v), IconState::Off);
    }

    #[test]
    fn header_texts() {
        let mut s = parse_status(ON).unwrap();
        s.default_is_hrtf = false;
        assert_eq!(
            header(&View {
                status: Some(s.clone())
            }),
            "HRTF: on - bypass off - 1 game"
        );
        s.bypass = true;
        s.games = 0;
        assert_eq!(
            header(&View {
                status: Some(s.clone())
            }),
            "HRTF: on - bypass on - no games"
        );
        s.games = 3;
        assert_eq!(
            header(&View {
                status: Some(s.clone())
            }),
            "HRTF: on - bypass on - 3 games"
        );
        s.node_reachable = false;
        assert_eq!(
            header(&View {
                status: Some(s.clone())
            }),
            "HRTF: starting (node not reachable)"
        );
        assert_eq!(header(&View::unavailable()), "hrtfctl unavailable");
    }

    #[test]
    fn pipewire_lost_is_visible() {
        let s = parse_status(&ON.replace("\"connected\"", "\"lost\"")).unwrap();
        let v = View { status: Some(s) };
        assert!(header(&v).contains("PipeWire"));
        assert_eq!(icon_state(&v), IconState::Error);
    }

    #[test]
    fn icon_states_and_names() {
        let mut s = parse_status(ON).unwrap();
        assert_eq!(
            icon_state(&View {
                status: Some(s.clone())
            })
            .icon_name(),
            "hrtf-linux-on"
        );
        s.bypass = true;
        assert_eq!(
            icon_state(&View { status: Some(s) }).icon_name(),
            "hrtf-linux-bypass"
        );
        assert_eq!(
            icon_state(&View::unavailable()).icon_name(),
            "hrtf-linux-off"
        );
        assert_eq!(IconState::Error.icon_name(), "hrtf-linux-error");
    }

    fn btn<'a>(m: &'a [Item], label: &str) -> &'a Item {
        m.iter()
            .find(|i| matches!(i, Item::Button { label: l, .. } | Item::Check { label: l, .. } if l == label))
            .unwrap_or_else(|| panic!("no item {label}"))
    }

    #[test]
    fn menu_unavailable_greys_controls() {
        let m = build_menu(&View::unavailable(), None, false);
        assert_eq!(m[0], Item::Header("hrtfctl unavailable".into()));
        assert!(matches!(
            btn(&m, "Enable HRTF (make it the default output)"),
            Item::Button { enabled: false, .. }
        ));
        assert!(matches!(
            btn(&m, "Bypass (A/B)"),
            Item::Check { enabled: false, .. }
        ));
        assert!(matches!(
            btn(&m, "Run calibration (hrtfctl fit)..."),
            Item::Button { enabled: false, .. }
        ));
        assert!(matches!(
            btn(&m, "Open config"),
            Item::Button { enabled: true, .. }
        ));
        assert!(matches!(
            btn(&m, "Open guide"),
            Item::Button { enabled: false, .. }
        ));
        assert!(matches!(
            btn(&m, "Quit tray"),
            Item::Button {
                enabled: true,
                action: Action::Quit,
                ..
            }
        ));
    }

    #[test]
    fn menu_on_offers_disable_and_bypass_toggle() {
        let v = View {
            status: Some(parse_status(ON).unwrap()),
        };
        let m = build_menu(&v, None, true);
        assert!(matches!(
            btn(&m, "Disable HRTF"),
            Item::Button {
                enabled: true,
                action: Action::Disable,
                ..
            }
        ));
        assert!(matches!(
            btn(&m, "Bypass (A/B)"),
            Item::Check {
                checked: false,
                enabled: true,
                on_toggle: Action::SetBypass(true),
                ..
            }
        ));
        assert!(matches!(
            btn(&m, "Open guide"),
            Item::Button { enabled: true, .. }
        ));
    }

    #[test]
    fn menu_bypassed_unchecks_to_off() {
        let mut s = parse_status(ON).unwrap();
        s.bypass = true;
        let m = build_menu(&View { status: Some(s) }, None, true);
        assert!(matches!(
            btn(&m, "Bypass (A/B)"),
            Item::Check {
                checked: true,
                on_toggle: Action::SetBypass(false),
                ..
            }
        ));
    }

    #[test]
    fn menu_off_offers_enable_and_bypass_disabled() {
        let s = parse_status(r#"{"service_active":false,"node_reachable":false}"#).unwrap();
        let m = build_menu(&View { status: Some(s) }, None, true);
        assert!(matches!(
            btn(&m, "Enable HRTF (make it the default output)"),
            Item::Button {
                enabled: true,
                action: Action::Enable,
                ..
            }
        ));
        assert!(matches!(
            btn(&m, "Bypass (A/B)"),
            Item::Check { enabled: false, .. }
        ));
    }

    #[test]
    fn menu_shows_and_dismisses_error() {
        let m = build_menu(
            &View::unavailable(),
            Some("on failed (exit 1): boom\nmore"),
            true,
        );
        assert!(m
            .iter()
            .any(|i| matches!(i, Item::Note(t) if t == "Last error: on failed (exit 1): boom")));
        assert!(matches!(
            btn(&m, "Dismiss error"),
            Item::Button {
                action: Action::DismissError,
                ..
            }
        ));
        let m2 = build_menu(&View::unavailable(), None, true);
        assert!(!m2.iter().any(|i| matches!(i, Item::Note(_))));
    }

    #[test]
    fn long_error_is_truncated_in_menu() {
        let long = "x".repeat(500);
        let m = build_menu(&View::unavailable(), Some(&long), true);
        let n = m
            .iter()
            .find_map(|i| {
                if let Item::Note(t) = i {
                    Some(t.clone())
                } else {
                    None
                }
            })
            .unwrap();
        assert!(n.chars().count() < 130 && n.ends_with("..."));
    }

    #[test]
    fn commands_map() {
        assert_eq!(hrtfctl_args(Action::Enable), Some(vec!["on"]));
        assert_eq!(hrtfctl_args(Action::Disable), Some(vec!["off"]));
        assert_eq!(
            hrtfctl_args(Action::SetBypass(true)),
            Some(vec!["bypass", "on"])
        );
        assert_eq!(
            hrtfctl_args(Action::SetBypass(false)),
            Some(vec!["bypass", "off"])
        );
        assert_eq!(hrtfctl_args(Action::Fit), None);
        assert_eq!(hrtfctl_args(Action::Quit), None);
    }

    #[test]
    fn failure_text_prefers_stderr_and_never_empty() {
        assert_eq!(
            failure_text("hrtfctl on", Some(1), "bad\nthing\n", "out"),
            "hrtfctl on failed (exit 1): bad / thing"
        );
        assert_eq!(
            failure_text("hrtfctl on", Some(2), "", "only out"),
            "hrtfctl on failed (exit 2): only out"
        );
        assert_eq!(
            failure_text("hrtfctl on", None, " ", ""),
            "hrtfctl on failed (killed by signal), no output"
        );
        assert!(
            failure_text("x", Some(1), &"y".repeat(1000), "")
                .chars()
                .count()
                <= 403 + 20
        );
    }

    #[test]
    fn hrtfctl_lookup_order() {
        let present =
            |ps: &'static [&'static str]| move |p: &Path| ps.iter().any(|x| Path::new(x) == p);
        let all = present(&[
            "/opt/b/hrtfctl",
            "/home/u/.local/bin/hrtfctl",
            "/usr/bin/hrtfctl",
        ]);
        let exe = Path::new("/opt/b");
        let home = Path::new("/home/u");
        assert_eq!(
            find_hrtfctl(Some(exe), Some(home), "/usr/bin", &all),
            Some(PathBuf::from("/opt/b/hrtfctl"))
        );
        let no_exe = present(&["/home/u/.local/bin/hrtfctl", "/usr/bin/hrtfctl"]);
        assert_eq!(
            find_hrtfctl(Some(exe), Some(home), "/usr/bin", &no_exe),
            Some(PathBuf::from("/home/u/.local/bin/hrtfctl"))
        );
        let only_path = present(&["/usr/bin/hrtfctl"]);
        assert_eq!(
            find_hrtfctl(Some(exe), Some(home), ":/bin:/usr/bin", &only_path),
            Some(PathBuf::from("/usr/bin/hrtfctl"))
        );
        assert_eq!(find_hrtfctl(None, None, "", &present(&[])), None);
    }

    #[test]
    fn guide_and_config_paths() {
        let yes = |p: &Path| p.ends_with("share/hrtf-linux/docs/USING.md");
        let g = find_guide(
            Some(Path::new("/h/.local/bin")),
            Some(Path::new("/h")),
            &yes,
        )
        .unwrap();
        assert!(g.starts_with("/h/.local/bin/../share"));
        assert_eq!(find_guide(None, None, &|_| false), None);
        assert_eq!(
            config_path(None, Some(Path::new("/h"))),
            Some(PathBuf::from("/h/.config/hrtf-linux/hrtf.toml"))
        );
        assert_eq!(
            config_path(Some("/x/c"), Some(Path::new("/h"))),
            Some(PathBuf::from("/x/c/hrtf-linux/hrtf.toml"))
        );
        assert_eq!(
            config_path(Some("rel"), Some(Path::new("/h"))),
            Some(PathBuf::from("/h/.config/hrtf-linux/hrtf.toml"))
        );
        assert_eq!(config_path(None, None), None);
    }

    #[test]
    fn terminal_choice_order() {
        assert_eq!(choose_terminal(&|_| true), Some("konsole"));
        assert_eq!(
            choose_terminal(&|t| t != "konsole"),
            Some("xdg-terminal-exec")
        );
        assert_eq!(choose_terminal(&|t| t == "xterm"), Some("xterm"));
        assert_eq!(
            choose_terminal(&|t| t == "x-terminal-emulator"),
            Some("x-terminal-emulator")
        );
        assert_eq!(choose_terminal(&|_| false), None);
    }

    #[test]
    fn terminal_argv_shapes() {
        let k = terminal_argv("konsole", Path::new("/h/.local/bin/hrtfctl"));
        assert_eq!(&k[..4], ["konsole", "-e", "sh", "-c"]);
        assert_eq!(k.last().unwrap(), "/h/.local/bin/hrtfctl");
        assert!(k[4].contains("\"$0\" fit"));
        let x = terminal_argv("xdg-terminal-exec", Path::new("/p/hrtfctl"));
        assert_eq!(&x[..3], ["xdg-terminal-exec", "sh", "-c"]);
    }

    #[test]
    fn underscores_are_escaped_in_labels() {
        assert_eq!(escape_label("a_b__c"), "a__b____c");
        let m = build_menu(&View::unavailable(), Some("hrtfctl_x failed"), true);
        assert!(m
            .iter()
            .any(|i| matches!(i, Item::Note(t) if t == "Last error: hrtfctl__x failed")));
    }

    #[test]
    fn poll_interval_backs_off() {
        assert_eq!(poll_interval(0), 2);
        assert_eq!(poll_interval(29), 2);
        assert_eq!(poll_interval(30), 10);
        assert_eq!(poll_interval(3600), 10);
    }

    #[test]
    fn x_terminal_emulator_only_for_known_targets() {
        assert!(x_terminal_target_ok("konsole"));
        assert!(x_terminal_target_ok("xterm"));
        assert!(!x_terminal_target_ok("gnome-terminal.wrapper"));
        assert!(!x_terminal_target_ok("alacritty"));
    }

    #[test]
    fn autostart_path_honours_xdg() {
        assert_eq!(
            autostart_path(None, Some(Path::new("/h"))),
            Some(PathBuf::from(
                "/h/.config/autostart/hrtf-linux-tray.desktop"
            ))
        );
        assert_eq!(
            autostart_path(Some("/x/c"), Some(Path::new("/h"))),
            Some(PathBuf::from("/x/c/autostart/hrtf-linux-tray.desktop"))
        );
        assert_eq!(autostart_path(None, None), None);
    }

    #[test]
    fn default_output_with_inactive_unit_still_offers_disable() {
        let j = ON.replace("\"service_active\":true", "\"service_active\":false");
        let m = build_menu(&st(&j), None, true);
        assert!(matches!(
            btn(&m, "Disable HRTF"),
            Item::Button {
                enabled: true,
                action: Action::Disable,
                ..
            }
        ));
        // node gone, stale default: still a way out, calibration not blocked (fit checks the real default)
        let j = r#"{"service_active":false,"default_sink":"hrtf.sink","node_reachable":false}"#;
        let m = build_menu(&st(j), None, true);
        assert!(matches!(
            btn(&m, "Disable HRTF"),
            Item::Button { enabled: true, .. }
        ));
        assert!(matches!(
            btn(&m, "Run calibration (hrtfctl fit)..."),
            Item::Button { enabled: true, .. }
        ));
    }

    #[test]
    fn system_output_suffix_on_exiting_and_pipewire_lost() {
        let v = st(&ON.replace("\"node_exiting\":false", "\"node_exiting\":true"));
        assert_eq!(header(&v), "HRTF: exiting - system output");
        let v = st(&ON.replace("\"connected\"", "\"lost\""));
        assert!(header(&v).ends_with("- system output"));
    }

    #[test]
    fn tooltip_matches_disable_button_when_default_and_per_game() {
        let j = ON.replace("\"service_active\":true", "\"service_active\":false");
        let v = st(&j); // per-game node that is also the default output
        assert!(tooltip(&v).1.contains("Disable HRTF switches"));
        assert!(!tooltip(&v).1.contains("Enable HRTF is unavailable"));
    }

    #[test]
    fn watcher_retry_window() {
        assert!(should_retry_watcher(0));
        assert!(should_retry_watcher(59));
        assert!(!should_retry_watcher(60));
    }

    const ALL_ICONS: [IconState; 7] = [
        IconState::On,
        IconState::Surround51,
        IconState::Surround71,
        IconState::Spatial,
        IconState::Off,
        IconState::Bypass,
        IconState::Error,
    ];

    fn view_with(extra: &str) -> View {
        let j = ON.replacen('{', &format!("{{{extra},"), 1);
        View {
            status: Some(parse_status(&j).unwrap()),
        }
    }

    /// The icon follows what the node reports, and only while it is really rendering.
    #[test]
    fn icon_shows_the_detected_mode() {
        let det = |d: &str| {
            view_with(&format!(
                "\"node_layout_mode\":\"auto\",\"node_detected\":\"{d}\""
            ))
        };
        assert_eq!(icon_state(&det("stereo")), IconState::On);
        assert_eq!(icon_state(&det("5.1")), IconState::Surround51);
        assert_eq!(icon_state(&det("7.1")), IconState::Surround71);
        // reserved wire value: shown if a node ever reports it, never inferred
        assert_eq!(icon_state(&det("spatial")), IconState::Spatial);
        // auto mode, nothing / something unknown reported: plain "on", no surround claim
        assert_eq!(icon_state(&det("")), IconState::On);
        assert_eq!(icon_state(&det("quad")), IconState::On);
        assert_eq!(
            icon_state(&view_with("\"node_layout_mode\":\"auto\"")),
            IconState::On
        );
        // fixed layouts
        assert_eq!(
            icon_state(&view_with("\"node_layout_mode\":\"5.1\"")),
            IconState::Surround51
        );
        assert_eq!(
            icon_state(&view_with("\"node_layout_mode\":\"7.1\"")),
            IconState::Surround71
        );
        assert_eq!(
            icon_state(&view_with("\"node_layout_mode\":\"stereo\"")),
            IconState::On
        );
        assert_eq!(
            icon_state(&view_with("\"node_layout_mode\":\"spatial\"")),
            IconState::On
        );
        // detection wins over nothing else: bypass, fault, lost PipeWire, starting keep their own icons
        for d in ["5.1", "7.1", "spatial"] {
            let mut v = det(d);
            let s = v.status.as_mut().unwrap();
            s.bypass = true;
            assert_eq!(icon_state(&v), IconState::Bypass);
            let mut v = det(d);
            v.status.as_mut().unwrap().node = NodeState::Fatal;
            assert_eq!(icon_state(&v), IconState::Error);
            let mut v = det(d);
            v.status.as_mut().unwrap().pipewire_ok = false;
            assert_eq!(icon_state(&v), IconState::Error);
            let mut v = det(d);
            v.status.as_mut().unwrap().node = NodeState::Starting;
            assert_eq!(icon_state(&v), IconState::Off);
            let mut v = det(d);
            v.status.as_mut().unwrap().node_reachable = false;
            assert_eq!(icon_state(&v), IconState::Off);
        }
    }

    #[test]
    fn tooltip_and_menu_name_the_mode() {
        let det = |d: &str| {
            view_with(&format!(
                "\"node_layout_mode\":\"auto\",\"node_detected\":\"{d}\""
            ))
        };
        for (d, head, tip) in [
            (
                "stereo",
                " - input stereo (upmix)",
                "Rendering: stereo upmix",
            ),
            ("5.1", " - input 5.1 surround", "Rendering: 5.1 surround"),
            ("7.1", " - input 7.1 surround", "Rendering: 7.1 surround"),
            (
                "spatial",
                " - input true spatial",
                "Rendering: true spatial",
            ),
        ] {
            let v = det(d);
            let m = build_menu(&v, None, false);
            assert!(
                matches!(&m[0], Item::Header(h) if h.contains(head)),
                "{d}: {:?}",
                m[0]
            );
            assert!(tooltip(&v).1.contains(tip), "{d}: {}", tooltip(&v).1);
        }
        let v = view_with("\"node_layout_mode\":\"7.1\"");
        assert!(header(&v).contains(" - layout 7.1 surround (fixed)"));
        assert!(tooltip(&v).1.contains("Rendering: 7.1 surround"));
        // auto + nothing reported, and a plain stereo node: stereo upmix, no "input" claim in the header
        let v = view_with("\"node_layout_mode\":\"auto\"");
        assert!(!header(&v).contains("input") && tooltip(&v).1.contains("Rendering: stereo upmix"));
        // not rendering: no mode line
        let mut v = det("7.1");
        v.status.as_mut().unwrap().bypass = true;
        assert!(!tooltip(&v).1.contains("Rendering"));
        assert!(!tooltip(&View::unavailable()).1.contains("Rendering"));
    }

    /// Colour: headphone pixel inside the left ear cup (0.175, 0.72) per state; badge: white text with a dark
    /// outline at whole-pixel positions, different text per state, and no status dot.
    #[test]
    fn surround_icons_have_their_colour_and_badge() {
        for &n in &ICON_SIZES {
            let px = |d: &[u8], x: i32, y: i32| {
                let o = ((y * n + x) * 4) as usize;
                (d[o], d[o + 1], d[o + 2], d[o + 3])
            };
            let mut texts = Vec::new();
            for (st, col) in [
                (IconState::Surround51, (0x2e, 0xc0, 0x4a)),
                (IconState::Surround71, (0x9a, 0x5c, 0xe6)),
                (IconState::Spatial, (0xe8, 0x4a, 0xd6)),
            ] {
                let d = render_icon(st, n);
                let band = px(&d, (0.175 * n as f32) as i32, (0.72 * n as f32) as i32);
                assert_eq!(band.0, 255, "{st:?} {n}");
                let near = |a: u8, b: u8| (a as i32 - b as i32).abs() <= 40;
                assert!(
                    near(band.1, col.0) && near(band.2, col.1) && near(band.3, col.2),
                    "{st:?} {n}: {band:?}"
                );
                let rows = badge_rows(st).unwrap();
                let (x0, y0, c) = badge_origin(st, n).unwrap();
                assert!(x0 >= 1 && y0 >= 1, "{st:?} {n}");
                assert!(
                    x0 + rows[0].len() as i32 * c < n && y0 + rows.len() as i32 * c < n,
                    "{st:?} {n}"
                );
                let mut text = Vec::new();
                for (cy, r) in rows.iter().enumerate() {
                    assert_eq!(r.len(), rows[0].len());
                    for (cx, ch) in r.bytes().enumerate() {
                        // every pixel of the cell
                        for sy in 0..c {
                            for sx in 0..c {
                                let p = px(&d, x0 + cx as i32 * c + sx, y0 + cy as i32 * c + sy);
                                if ch == b'#' {
                                    assert_eq!(
                                        p,
                                        (255, 255, 255, 255),
                                        "{st:?} {n} cell {cx},{cy}"
                                    );
                                } else {
                                    assert_ne!(
                                        p,
                                        (255, 255, 255, 255),
                                        "{st:?} {n} cell {cx},{cy}"
                                    );
                                }
                            }
                        }
                        text.push(ch == b'#');
                    }
                }
                // outline: the pixel left of the first set cell of row 0 is dark and opaque
                let first = rows[0].bytes().position(|b| b == b'#').unwrap() as i32;
                assert_eq!(
                    px(&d, x0 + first * c - 1, y0),
                    (255, 24, 24, 24),
                    "{st:?} {n}"
                );
                // exactly the text is pure white
                let white = d.chunks(4).filter(|p| *p == [255, 255, 255, 255]).count() as i32;
                assert_eq!(
                    white,
                    text.iter().filter(|&&t| t).count() as i32 * c * c,
                    "{st:?} {n}"
                );
                texts.push(text);
            }
            assert!(texts[0] != texts[1] && texts[1] != texts[2] && texts[0] != texts[2]);
            // the non-badge states carry no white text
            for st in [
                IconState::On,
                IconState::Off,
                IconState::Bypass,
                IconState::Error,
            ] {
                assert!(badge_rows(st).is_none() && badge_origin(st, n).is_none());
                assert!(
                    !render_icon(st, n)
                        .chunks(4)
                        .any(|p| p == [255, 255, 255, 255]),
                    "{st:?} {n}"
                );
            }
        }
        assert_eq!(IconState::Surround51.icon_name(), "hrtf-linux-on");
    }

    fn opaque(d: &[u8]) -> usize {
        d.chunks(4).filter(|p| p[0] > 200).count()
    }

    #[test]
    fn icons_have_every_size_and_are_not_blank() {
        for st in ALL_ICONS {
            let pm = icon_pixmaps(st);
            assert_eq!(pm.iter().map(|p| p.0).collect::<Vec<_>>(), ICON_SIZES);
            for (w, h, d) in pm {
                assert_eq!((w, h), (w, w));
                assert_eq!(d.len(), (w * h * 4) as usize);
                let px = (w * h) as usize;
                assert!(
                    opaque(&d) > px / 12,
                    "{st:?} {w}: only {} opaque of {px}",
                    opaque(&d)
                );
                assert!(opaque(&d) < px * 3 / 4, "{st:?} {w}: nearly solid");
                assert_eq!(&d[0..4], &[0, 0, 0, 0], "corner must be transparent");
            }
        }
    }

    #[test]
    fn icons_differ_per_state_and_dot_is_coloured() {
        let r: Vec<Vec<u8>> = [
            IconState::On,
            IconState::Off,
            IconState::Bypass,
            IconState::Error,
        ]
        .iter()
        .map(|&s| render_icon(s, 32))
        .collect();
        for &n in &ICON_SIZES {
            let all: Vec<Vec<u8>> = ALL_ICONS.iter().map(|&s| render_icon(s, n)).collect();
            for i in 0..all.len() {
                for j in i + 1..all.len() {
                    assert_ne!(
                        all[i], all[j],
                        "{:?} vs {:?} at {n}",
                        ALL_ICONS[i], ALL_ICONS[j]
                    );
                }
            }
        }
        // centre of the status dot (0.5, 0.74): ARGB byte order, green for On
        let at = |d: &[u8]| {
            let o = ((23 * 32 + 16) * 4) as usize;
            (d[o], d[o + 1], d[o + 2], d[o + 3])
        };
        assert_eq!(at(&r[0]), (255, 0x2e, 0xc0, 0x4a));
        assert_eq!(at(&r[3]), (255, 0xe0, 0x3a, 0x4a)); // error: red
    }

    #[test]
    fn icon_edges_carry_a_dark_halo_for_contrast() {
        // some translucent-or-opaque pixel is darker than both glyph colours' blue channel (halo is ~24)
        let d = render_icon(IconState::On, 48);
        assert!(d
            .chunks(4)
            .any(|p| p[0] > 0 && p[1] < 80 && p[2] < 80 && p[3] < 80));
    }
}
