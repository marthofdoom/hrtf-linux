// SPDX-License-Identifier: MIT
//! hrtf-tray: StatusNotifierItem tray icon for hrtf-linux (KDE Plasma).
//!
//! A thin UI: it shells out to the installed `hrtfctl` and never links hrtf-core or touches the audio path.
//! It never panics on purpose (workspace release profile aborts on panic): every failure is logged to stderr
//! and shown to the user, then the tray keeps running.

mod model;
mod proc;

use ksni::blocking::{Handle, TrayMethods};
use model::{Action, IconState, Item, View};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn touch(a: &Mutex<Instant>) {
    *a.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
}

fn since_active(a: &Mutex<Instant>) -> u64 {
    a.lock()
        .unwrap_or_else(|e| e.into_inner())
        .elapsed()
        .as_secs()
}

enum Msg {
    /// Poll now (after an action).
    Nudge,
    Do(Action),
}

/// Where things live; resolved fresh on every use so an install made while the tray runs is picked up.
#[derive(Clone)]
struct Env {
    home: Option<PathBuf>,
    exe_dir: Option<PathBuf>,
    path_var: String,
    xdg_config_home: Option<String>,
}

impl Env {
    fn from_process() -> Env {
        Env {
            home: std::env::var_os("HOME").map(PathBuf::from),
            exe_dir: std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf)),
            path_var: std::env::var("PATH").unwrap_or_default(),
            xdg_config_home: std::env::var("XDG_CONFIG_HOME").ok(),
        }
    }
    fn hrtfctl(&self) -> Option<PathBuf> {
        model::find_hrtfctl(
            self.exe_dir.as_deref(),
            self.home.as_deref(),
            &self.path_var,
            &|p| p.is_file(),
        )
    }
    fn guide(&self) -> Option<PathBuf> {
        model::find_guide(self.exe_dir.as_deref(), self.home.as_deref(), &|p| {
            p.is_file()
        })
    }
}

struct HrtfTray {
    view: View,
    last_error: Option<String>,
    guide_available: bool,
    tx: Sender<Msg>,
    active: Arc<Mutex<Instant>>,
}

impl HrtfTray {
    fn state(&self) -> IconState {
        model::icon_state(&self.view)
    }
}

impl ksni::Tray for HrtfTray {
    fn id(&self) -> String {
        "hrtf-linux".into()
    }
    fn title(&self) -> String {
        "hrtf-linux".into()
    }
    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        pixmaps(self.state())
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        let (title, description) = model::tooltip(&self.view);
        ksni::ToolTip {
            icon_name: String::new(),
            icon_pixmap: pixmaps(self.state()),
            title,
            description,
        }
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{CheckmarkItem, StandardItem};
        use ksni::MenuItem;
        let send = |tx: &Sender<Msg>, a: Action| {
            if tx.send(Msg::Do(a)).is_err() {
                eprintln!("hrtf-tray: controller thread is gone, action dropped");
            }
        };
        model::build_menu(&self.view, self.last_error.as_deref(), self.guide_available)
            .into_iter()
            .map(|it| match it {
                Item::Separator => MenuItem::Separator,
                Item::Header(label) | Item::Note(label) => StandardItem {
                    label,
                    enabled: false,
                    ..Default::default()
                }
                .into(),
                Item::Button {
                    label,
                    enabled,
                    action,
                } => {
                    let tx = self.tx.clone();
                    StandardItem {
                        label,
                        enabled,
                        activate: Box::new(move |_| send(&tx, action)),
                        ..Default::default()
                    }
                    .into()
                }
                Item::Check {
                    label,
                    checked,
                    enabled,
                    on_toggle,
                } => {
                    let tx = self.tx.clone();
                    CheckmarkItem {
                        label,
                        checked,
                        enabled,
                        activate: Box::new(move |_| send(&tx, on_toggle)),
                        ..Default::default()
                    }
                    .into()
                }
            })
            .collect()
    }
    fn menu_about_to_show(&mut self) {
        touch(&self.active);
        let _ = self.tx.send(Msg::Nudge); // refresh now
    }
    fn watcher_offline(&self, reason: ksni::OfflineReason) -> bool {
        eprintln!(
            "hrtf-tray: StatusNotifierWatcher went away ({reason:?}); waiting for it to come back"
        );
        true
    }
    fn watcher_online(&self) {
        eprintln!("hrtf-tray: StatusNotifierWatcher is back");
    }
}

// ------------------------------------------------------------------ controller (poll + actions)

fn poll_status(env: &Env) -> View {
    let Some(ctl) = env.hrtfctl() else {
        return View::unavailable();
    };
    match proc::run_capture(&ctl, &["status", "--json"], Duration::from_secs(5)) {
        Ok(c) => match model::parse_status(&c.stdout) {
            Ok(s) => View { status: Some(s) },
            Err(e) => {
                eprintln!(
                    "hrtf-tray: unusable `hrtfctl status --json` output ({e}); stderr: {}",
                    c.stderr.trim()
                );
                View::unavailable()
            }
        },
        Err(e) => {
            eprintln!("hrtf-tray: {e}");
            View::unavailable()
        }
    }
}

fn notify(env: &Env, text: &str) {
    if proc::on_path("notify-send", &env.path_var) {
        let args = [
            "-a",
            "hrtf-linux",
            "-u",
            "critical",
            "-i",
            "dialog-error",
            "hrtf-linux",
            text,
        ];
        if let Err(e) = proc::run_capture(Path::new("notify-send"), &args, Duration::from_secs(5)) {
            eprintln!("hrtf-tray: notify-send: {e}");
        }
    }
}

/// Run one action. Returns an error text to show, or None.
fn perform(env: &Env, a: Action) -> Option<String> {
    match a {
        Action::Enable | Action::Disable | Action::SetBypass(_) => {
            let args = model::hrtfctl_args(a)?;
            let what = format!("hrtfctl {}", args.join(" "));
            let Some(ctl) = env.hrtfctl() else {
                return Some(format!("{what} failed: hrtfctl not found (looked next to hrtf-tray, ~/.local/bin, PATH)"));
            };
            let timeout = if matches!(a, Action::SetBypass(_)) {
                10
            } else {
                60
            };
            match proc::run_capture(&ctl, &args, Duration::from_secs(timeout)) {
                Ok(c) if c.exit == Some(0) => None,
                Ok(c) => Some(model::failure_text(&what, c.exit, &c.stderr, &c.stdout)),
                Err(e) => Some(format!("{what} failed: {e}")),
            }
        }
        Action::Fit => {
            let Some(ctl) = env.hrtfctl() else {
                return Some("cannot start calibration: hrtfctl not found".into());
            };
            let Some(term) = model::choose_terminal(&|t| terminal_usable(env, t)) else {
                return Some(format!(
                    "cannot start calibration: no terminal found (tried {})",
                    model::TERMINALS.join(", ")
                ));
            };
            proc::spawn_detached(&model::terminal_argv(term, &ctl)).err()
        }
        Action::OpenConfig => {
            let Some(p) = model::config_path(env.xdg_config_home.as_deref(), env.home.as_deref())
            else {
                return Some("cannot locate the config file (HOME is not set)".into());
            };
            if !p.is_file() {
                return Some(format!(
                    "config file {} does not exist (run tools/install.sh)",
                    p.display()
                ));
            }
            proc::spawn_detached(&["xdg-open".into(), p.display().to_string()]).err()
        }
        Action::OpenGuide => match env.guide() {
            Some(p) => proc::spawn_detached(&["xdg-open".into(), p.display().to_string()]).err(),
            None => Some(
                "guide not installed (expected <prefix>/share/hrtf-linux/docs/USING.md)".into(),
            ),
        },
        Action::DismissError | Action::Quit => None,
    }
}

/// On PATH, and for the `x-terminal-emulator` alternatives link also resolving to an emulator known to accept `-e sh -c ...`.
fn terminal_usable(env: &Env, t: &str) -> bool {
    if !proc::on_path(t, &env.path_var) {
        return false;
    }
    if t != "x-terminal-emulator" {
        return true;
    }
    env.path_var
        .split(':')
        .filter(|d| !d.is_empty())
        .map(|d| Path::new(d).join(t))
        .find(|p| p.exists())
        .and_then(|p| std::fs::canonicalize(p).ok())
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .is_some_and(|n| model::x_terminal_target_ok(&n))
}

fn controller(
    env: Env,
    handle: Handle<HrtfTray>,
    rx: Receiver<Msg>,
    tx: Sender<Msg>,
    active: Arc<Mutex<Instant>>,
) {
    let busy = Arc::new(AtomicBool::new(false));
    let mut shown = handle.update(|t| t.view.clone());
    loop {
        if proc::STOP.load(Ordering::SeqCst) || handle.is_closed() {
            return;
        }
        match rx.recv_timeout(Duration::from_secs(model::poll_interval(since_active(
            &active,
        )))) {
            Ok(Msg::Do(Action::Quit)) => {
                proc::STOP.store(true, Ordering::SeqCst);
                return;
            }
            Ok(Msg::Do(Action::DismissError)) => {
                handle.update(|t| t.last_error = None);
                continue;
            }
            Ok(Msg::Do(a)) => {
                touch(&active);
                if busy.swap(true, Ordering::SeqCst) {
                    eprintln!("hrtf-tray: previous action still running, ignoring {a:?}");
                    continue;
                }
                let (env, h, tx, busy) = (env.clone(), handle.clone(), tx.clone(), busy.clone());
                std::thread::spawn(move || {
                    if let Some(err) = perform(&env, a) {
                        eprintln!("hrtf-tray: {err}");
                        h.update(|t| t.last_error = Some(err.clone()));
                        // notify-send can stall without a notification daemon: never hold up the next action.
                        let env = env.clone();
                        std::thread::spawn(move || notify(&env, &err));
                    }
                    busy.store(false, Ordering::SeqCst);
                    let _ = tx.send(Msg::Nudge);
                });
                continue;
            }
            Ok(Msg::Nudge) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let v = poll_status(&env);
        if shown.as_ref() != Some(&v) {
            let guide = env.guide().is_some();
            handle.update(|t| {
                t.view = v.clone();
                t.guide_available = guide;
            });
            shown = Some(v);
            touch(&active); // state changed: stay on the fast poll for a while
        }
    }
}

// ------------------------------------------------------------------ startup

const HELP: &str = "hrtf-tray: system tray icon for hrtf-linux (KDE StatusNotifierItem)\n\
usage: hrtf-tray [--uninstall-hint | --version | --help]\n\
It shells out to hrtfctl (next to this binary, ~/.local/bin, PATH) and never touches the audio path.\n\
Quitting the tray does not stop the HRTF node.\n";

fn uninstall_hint(env: &Env) {
    let auto = model::autostart_path(env.xdg_config_home.as_deref(), env.home.as_deref())
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "~/.config/autostart/hrtf-linux-tray.desktop".into());
    println!("To stop the tray icon starting at login:");
    println!("  rm -f '{auto}'");
    println!(
        "To stop it now (the HRTF node keeps running):  pkill -x hrtf-tray   (or menu: Quit tray)"
    );
    println!("To remove everything the installer put in place:  tools/install.sh --uninstall");
}

/// Rendered in code for every size: the icon never depends on the icon theme (no index.theme / cache needed).
fn pixmaps(s: IconState) -> Vec<ksni::Icon> {
    model::icon_pixmaps(s)
        .into_iter()
        .map(|(width, height, data)| ksni::Icon {
            width,
            height,
            data,
        })
        .collect()
}

/// Debug aid: ask the session bus whether a StatusNotifierHost is registered (logged only, never acted on).
fn log_watcher_status() {
    let args = [
        "--user",
        "get-property",
        "org.kde.StatusNotifierWatcher",
        "/StatusNotifierWatcher",
        "org.kde.StatusNotifierWatcher",
        "IsStatusNotifierHostRegistered",
    ];
    match proc::run_capture(Path::new("busctl"), &args, Duration::from_secs(3)) {
        Ok(c) if c.exit == Some(0) => eprintln!(
            "hrtf-tray: StatusNotifierWatcher reports IsStatusNotifierHostRegistered = {}",
            c.stdout.trim()
        ),
        Ok(c) => eprintln!(
            "hrtf-tray: StatusNotifierWatcher host status unavailable: {}",
            c.stderr.trim()
        ),
        Err(e) => eprintln!("hrtf-tray: StatusNotifierWatcher host status not checked ({e})"),
    }
}

fn main() {
    let env = Env::from_process();
    let arg1 = std::env::args_os().nth(1);
    match arg1.as_ref().map(|a| a.to_str().unwrap_or("<non-utf8>")) {
        None => {}
        Some("--uninstall-hint") => {
            uninstall_hint(&env);
            return;
        }
        Some("--version") => {
            println!("hrtf-tray {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        Some("--help") | Some("-h") => {
            print!("{HELP}");
            return;
        }
        Some(other) => {
            eprintln!("hrtf-tray: unknown argument '{other}'\n{HELP}");
            std::process::exit(2);
        }
    }

    // Single instance (the SNI bus name carries the PID, so it cannot serve as the lock).
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    let lock_file = proc::lock_path(std::env::var("XDG_RUNTIME_DIR").ok().as_deref(), uid);
    let _lock = match proc::acquire_lock(&lock_file) {
        Ok(proc::Lock::Held(f)) => f,
        Ok(proc::Lock::Taken) => return, // another tray is running: quiet exit
        Err(e) => {
            eprintln!("hrtf-tray: {e}");
            std::process::exit(1);
        }
    };
    if let Err(e) = proc::install_signal_handlers() {
        eprintln!("hrtf-tray: {e} (SIGTERM will not exit cleanly)");
    }

    eprintln!(
        "hrtf-tray: icon: built-in rendered pixmaps {:?} px (no icon-theme lookup, icon_name empty)",
        model::ICON_SIZES
    );
    log_watcher_status();
    let first = poll_status(&env);
    let (tx, rx) = channel::<Msg>();

    // The StatusNotifierWatcher may not be up yet (autostart at login): retry for a while.
    let active = Arc::new(Mutex::new(Instant::now()));
    let started = Instant::now();
    let handle = loop {
        let tray = HrtfTray {
            view: first.clone(),
            last_error: None,
            guide_available: env.guide().is_some(),
            tx: tx.clone(),
            active: active.clone(),
        };
        match tray.spawn() {
            Ok(h) => break h,
            Err(e) => {
                if proc::STOP.load(Ordering::SeqCst) {
                    return;
                }
                if !model::should_retry_watcher(started.elapsed().as_secs()) {
                    eprintln!(
                        "hrtf-tray: no StatusNotifierWatcher after {} s ({e}). Is a system tray (KDE Plasma panel) running? Giving up.",
                        model::WATCHER_RETRY_SECS
                    );
                    std::process::exit(1);
                }
                eprintln!("hrtf-tray: waiting for the system tray ({e}); retrying");
                std::thread::sleep(Duration::from_secs(2));
            }
        }
    };

    {
        let (env, h, tx, active) = (env.clone(), handle.clone(), tx.clone(), active.clone());
        std::thread::spawn(move || controller(env, h, rx, tx, active));
    }
    while !proc::STOP.load(Ordering::SeqCst) && !handle.is_closed() {
        std::thread::sleep(Duration::from_millis(200));
    }
    drop(handle.shutdown()); // do not wait: a hung bus must not block exit
    std::thread::sleep(Duration::from_millis(100));
}
