//! `hrtf-pw`: the PipeWire node (M2). Shape (D-023): a capture stream with
//! `media.class = Audio/Sink` (the sink apps target, `hrtf.sink`) and a playback
//! stream (`hrtf.sink.output`, linked to the real device), in one `node.group` and
//! `node.link-group`. The capture process only triggers the playback stream; the
//! playback process dequeues the capture buffer and runs hrtf-core through
//! [`hrtf_pw::rt::RtState`] (no allocation/lock/syscall/panic, D-024).
//!
//! Threads: PipeWire main loop (params, 1 s monitor/log timer), PipeWire data loop
//! (RT: process callbacks), setup worker (builds engines off the RT thread, frees old
//! ones), control socket (D-025).
//!
//! `unsafe` is confined to buffer access in the process callbacks (raw `pw_buffer` /
//! `spa_data`, as the safe crate does not expose planar buffer slices) and to calling
//! `pw_stream_*` on the other stream from inside a callback.

use hrtf_core::render::Faults;
use hrtf_core::{Hrtf, Layout, RenderConfig};
use hrtf_pw::adapter::MAX_PLANES;
use hrtf_pw::chmap;
use hrtf_pw::config::NodeConfig;
use hrtf_pw::control;
use hrtf_pw::engine::{Engine, EngineSpec};
use hrtf_pw::lease::{IdleTracker, Leases, Verdict};
use hrtf_pw::mailbox::Mailbox;
use hrtf_pw::rt::RtState;
use hrtf_pw::shared::{Counters, JsonObj, Shared};
use pipewire as pw;
use pw::spa;
use pw::stream::{Stream, StreamFlags, StreamRc};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::ptr;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// chmap's position ids must be the SPA ones.
const _: () = {
    assert!(chmap::MONO == spa::sys::SPA_AUDIO_CHANNEL_MONO);
    assert!(chmap::FL == spa::sys::SPA_AUDIO_CHANNEL_FL);
    assert!(chmap::FR == spa::sys::SPA_AUDIO_CHANNEL_FR);
    assert!(chmap::FC == spa::sys::SPA_AUDIO_CHANNEL_FC);
    assert!(chmap::LFE == spa::sys::SPA_AUDIO_CHANNEL_LFE);
    assert!(chmap::SL == spa::sys::SPA_AUDIO_CHANNEL_SL);
    assert!(chmap::SR == spa::sys::SPA_AUDIO_CHANNEL_SR);
    assert!(chmap::RC == spa::sys::SPA_AUDIO_CHANNEL_RC);
    assert!(chmap::RL == spa::sys::SPA_AUDIO_CHANNEL_RL);
    assert!(chmap::RR == spa::sys::SPA_AUDIO_CHANNEL_RR);
};

macro_rules! log {
    ($lvl:expr, $($a:tt)*) => {
        eprintln!("hrtf-pw[{}]: {}", $lvl, format!($($a)*))
    };
}

const USAGE: &str = "\
hrtf-pw - PipeWire HRTF sink node (M2)

USAGE: hrtf-pw [--config PATH] [--name NODE] [--description TEXT] [--layout auto|stereo|mono|5.1|7.1]
               [--block N] [--bypass on|off] [--upmix on|off] [--hrir PATH]
               [--target NODE|none|@previous] [--socket PATH] [--force-quantum N]
               [--exit-when-idle[=GRACE_SECS]]
  --layout        auto = a 7.1 sink whose content decides: stereo upmix, 5.1 or 7.1 (D-250)
  --config        TOML file (default: $XDG_CONFIG_HOME/hrtf-linux/hrtf.toml if present, else built-ins)
  --target        output target: a node name, 'none' (no autoconnect; link by hand), '@previous'
                  (the sink that was default before `hrtfctl on`, from its state file); default: session manager
  --force-quantum sets node.force-quantum on THIS node's two streams only (tests/measurement)
  --exit-when-idle  exit cleanly once no `lease` connection has been open for GRACE_SECS (default 5,
                  [node] idle_grace_s) (D-050, D-060). Started by `hrtfctl run`; a node started
                  without it is never stopped by leases.
  HRIR lookup: absolute path; relative to the config file; $HRTF_LINUX_DATA; <exe>/../../data/hrtf;
                  <exe>/../share/hrtf-linux/hrtf; /usr/{local/,}share/hrtf-linux/hrtf (D-064).
Control: hrtfctl status|bypass, or the socket protocol in DECISIONS D-025.
";

struct Opts {
    cfg: NodeConfig,
    force_quantum: Option<u32>,
    /// `--exit-when-idle`: grace in seconds.
    exit_when_idle: Option<f64>,
}

fn parse_args() -> Result<Opts, String> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut kv: Vec<(String, String)> = Vec::new();
    let mut idle_flag: Option<Option<f64>> = None;
    let mut it = argv.iter();
    while let Some(a) = it.next() {
        if a == "--help" || a == "-h" {
            print!("{USAGE}");
            std::process::exit(0);
        }
        if let Some(g) = hrtf_pw::lease::parse_flag(a)? {
            idle_flag = Some(g);
            continue;
        }
        let Some(k) = a.strip_prefix("--") else {
            return Err(format!("unexpected argument '{a}'"));
        };
        let v = it.next().ok_or_else(|| format!("--{k} needs a value"))?;
        kv.push((k.to_string(), v.clone()));
    }
    let cfg_path = kv
        .iter()
        .find(|(k, _)| k == "config")
        .map(|(_, v)| PathBuf::from(v))
        .or_else(|| {
            let base = std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
            let p = base.join("hrtf-linux/hrtf.toml");
            p.exists().then_some(p)
        });
    let mut cfg = match &cfg_path {
        Some(p) => NodeConfig::load(p)?,
        None => NodeConfig::default(),
    };
    let onoff = |k: &str, v: &str| match v {
        "on" | "true" => Ok(true),
        "off" | "false" => Ok(false),
        _ => Err(format!("--{k} {v}: on|off")),
    };
    let mut force_quantum = None;
    for (k, v) in &kv {
        match k.as_str() {
            "config" => {}
            "name" => cfg.name = v.clone(),
            "description" => cfg.description = v.clone(),
            "layout" => {
                cfg.set_layout(v).map_err(|e| format!("--{e}"))?;
            }
            "block" => cfg.block = v.parse().map_err(|_| format!("--block {v}"))?,
            "bypass" => cfg.bypass = onoff(k, v)?,
            "upmix" => cfg.upmix = onoff(k, v)?,
            "hrir" => {
                cfg.hrir = PathBuf::from(v);
                cfg.hrir_raw = None;
                cfg.base = None;
            }
            "target" => cfg.target = if v.is_empty() { None } else { Some(v.clone()) },
            "socket" => cfg.socket = Some(PathBuf::from(v)),
            "force-quantum" => {
                force_quantum = Some(v.parse().map_err(|_| format!("--force-quantum {v}"))?)
            }
            _ => return Err(format!("unknown option --{k}")),
        }
    }
    cfg.validate()?;
    if let Some(p) = &cfg_path {
        log!("info", "config {}", p.display());
    }
    let exit_when_idle = idle_flag.map(|g| g.unwrap_or(cfg.idle_grace_s));
    Ok(Opts {
        cfg,
        force_quantum,
        exit_when_idle,
    })
}

/// `@previous`: the sink `hrtfctl on` recorded as the default before switching.
fn previous_default_sink() -> Option<String> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    let text = std::fs::read_to_string(base.join("hrtf-linux/state.json")).ok()?;
    let key = "\"previous_default_sink\"";
    let rest = &text[text.find(key)? + key.len()..];
    let rest = rest
        .trim_start()
        .strip_prefix(':')?
        .trim_start()
        .strip_prefix('"')?;
    let end = rest.find('"')?;
    let v = &rest[..end];
    (!v.is_empty()).then(|| v.to_string())
}

fn format_pod(channels: u32, pos: &[u32], rate: u32) -> Vec<u8> {
    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::F32P);
    info.set_channels(channels);
    if rate > 0 {
        info.set_rate(rate);
    }
    let mut p = [0u32; spa::sys::SPA_AUDIO_MAX_CHANNELS as usize];
    p[..pos.len()].copy_from_slice(pos);
    info.set_position(p);
    let obj = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: info.into(),
    };
    spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(obj),
    )
    .map(|r| r.0.into_inner())
    .unwrap_or_default()
}

fn parse_format(param: &spa::pod::Pod) -> Option<spa::param::audio::AudioInfoRaw> {
    use spa::param::format::{MediaSubtype, MediaType};
    let (mt, ms) = spa::param::format_utils::parse_format(param).ok()?;
    if mt != MediaType::Audio || ms != MediaSubtype::Raw {
        return None;
    }
    let mut info = spa::param::audio::AudioInfoRaw::default();
    info.parse(param).ok()?;
    Some(info)
}

/// Rate to pre-build for: `default.clock.rate` from PipeWire's config if readable, else 48000.
fn default_clock_rate() -> u32 {
    let mut files = vec![];
    if let Some(h) = std::env::var_os("HOME") {
        let d = PathBuf::from(h).join(".config/pipewire");
        files.push(d.join("pipewire.conf"));
        if let Ok(rd) = std::fs::read_dir(d.join("pipewire.conf.d")) {
            let mut v: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
            v.sort();
            files.extend(v);
        }
    }
    files.insert(0, PathBuf::from("/usr/share/pipewire/pipewire.conf"));
    let mut rate = 48000;
    for f in files {
        let Ok(t) = std::fs::read_to_string(&f) else {
            continue;
        };
        for line in t.lines() {
            let l = line.trim();
            if let Some(v) = l.strip_prefix("default.clock.rate") {
                let v = v.trim_start_matches([' ', '=', ':']).trim();
                if let Ok(r) = v.split_whitespace().next().unwrap_or("").parse::<u32>() {
                    rate = r;
                }
            }
        }
    }
    rate
}

// ---------------------------------------------------------------- setup worker

enum Req {
    Format {
        gen: u64,
        rate: u32,
        channels: usize,
        positions: Vec<u32>,
    },
    Rebuild,
    Quit,
}

#[derive(Default)]
struct WorkerInfo {
    gen: u64,
    /// The engine detects its layout from the content (D-250).
    auto: bool,
    plan: String,
    plan_warning: bool,
    rate: u32,
    channels: usize,
    faults: Option<Arc<Faults>>,
    build_ms: f64,
    last_error: Option<String>,
    builds: u64,
}

struct Worker {
    cfg: NodeConfig,
    to_rt: Arc<Mailbox<Engine>>,
    from_rt: Arc<Mailbox<Engine>>,
    shared: Arc<Shared>,
    info: Arc<Mutex<WorkerInfo>>,
    hrtf: HashMap<u32, Hrtf>,
    last: Option<(u64, u32, usize, Vec<u32>)>,
}

impl Worker {
    fn run(mut self, rx: mpsc::Receiver<Req>) {
        let mut pending: Option<(u64, u32, usize, Vec<u32>)> = None;
        loop {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(Req::Format {
                    gen,
                    rate,
                    channels,
                    positions,
                }) => pending = Some((gen, rate, channels, positions)),
                Ok(Req::Rebuild) => {
                    if let Some(l) = &self.last {
                        // Same format, new engine (clears a fatal latch).
                        pending = Some(l.clone());
                    }
                }
                Ok(Req::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            // Free engines the RT thread handed back.
            drop(self.from_rt.take());
            if let Some(req) = pending.take() {
                // A newer format supersedes an engine the RT thread has not taken yet.
                drop(self.to_rt.take());
                self.build(req);
            }
        }
        drop(self.to_rt.take());
        drop(self.from_rt.take());
    }

    fn build(&mut self, req: (u64, u32, usize, Vec<u32>)) {
        let (gen, rate, channels, ref positions) = req;
        if gen != self.shared.format_gen.load(Ordering::Acquire) {
            return; // stale: a newer format is already queued
        }
        let t0 = Instant::now();
        let plan = chmap::plan(channels, positions);
        let desc = plan.describe();
        if plan.kind.is_warning() {
            log!(
                "WARN",
                "negotiated layout is not a clean match: {desc}. Rendering it as {} \
                 (see DESIGN 'node'); fix the stream's channel map to get the exact path",
                plan.layout.name()
            );
        } else {
            log!("info", "format {rate} Hz, {desc}");
        }
        let hrtf = match self.hrtf.get(&rate) {
            Some(h) => h,
            None => {
                match hrtf_core::prepare_personal(&self.cfg.hrir, rate as f64, &self.cfg.personal())
                {
                    Ok(h) => {
                        log!(
                            "info",
                            "HRIR {} prepared at {rate} Hz ({} taps, EQ {} taps) in {} ms",
                            self.cfg.hrir.display(),
                            h.set.ir_len(),
                            h.report.eq_len,
                            t0.elapsed().as_millis()
                        );
                        let pr = &h.report.pinna;
                        if pr.applied {
                            log!(
                            "info",
                            "pinna_strength {} (smooth {} oct), pinna_freq_scale {}: IR {} -> {} taps native, {:.0} ms",
                            pr.params.strength,
                            pr.params.smooth_oct,
                            pr.params.freq_scale,
                            pr.from_len,
                            pr.to_len,
                            pr.ms
                        );
                        }
                        let ir = &h.report.itd;
                        if ir.applied {
                            log!(
                            "info",
                            "itd_scale {}: max ITD {:.0} us, far-ear shift up to {:+.2} samples native, IR {} -> {} taps native, {:.0} ms",
                            ir.scale,
                            ir.max_itd_us,
                            ir.max_shift,
                            ir.from_len,
                            ir.to_len,
                            ir.ms
                        );
                        }
                        self.hrtf.entry(rate).or_insert(h)
                    }
                    Err(e) => {
                        return self.fail(gen, format!("HRIR {}: {e}", self.cfg.hrir.display()));
                    }
                }
            }
        };
        let mut render = RenderConfig::new(plan.layout, self.cfg.upmix, self.cfg.block);
        render.lf_crossover_hz = self.cfg.lf_crossover_hz;
        render.lfe_gain_db = self.cfg.lfe_gain_db;
        render.upmix_params.mode = self.cfg.upmix_mode;
        render.upmix_params.synth = self.cfg.upmix_synth;
        render.upmix_params.pan_center = self.cfg.pan_center;
        // Validated at config load (non-RT); the room is off by default (D-110).
        render.room = match self.cfg.room_params() {
            Ok(p) => p,
            Err(e) => return self.fail(gen, format!("room: {e}")),
        };
        let spec = EngineSpec {
            gen,
            rate,
            plan: plan.clone(),
            render,
            max_quantum: self.cfg.max_quantum,
            fade_samples: self.cfg.fade_samples(rate),
            start_dry: true,
            auto: self.cfg.auto_layout.then(hrtf_core::AutoParams::default),
        };
        let engine = match Engine::new(hrtf, &spec) {
            Ok(e) => e,
            Err(e) => return self.fail(gen, e),
        };
        let auto = engine.is_auto();
        if self.cfg.auto_layout && !auto {
            log!(
                "WARN",
                "layout = \"auto\" needs the 7.1 format it advertises, but {desc} was negotiated: \
                 no content detection, rendering it as fixed {}",
                plan.layout.name()
            );
        }
        let faults = engine.faults();
        if let Err(e) = self.to_rt.put(Box::new(engine)) {
            drop(e); // cannot happen: emptied above, only this thread puts
            return self.fail(gen, "engine mailbox busy".into());
        }
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        log!(
            "info",
            "engine gen {gen} ready in {ms:.0} ms: block {}, upmix {}, max quantum {}{}",
            self.cfg.block,
            self.cfg.upmix && (plan.layout == Layout::Stereo || auto),
            self.cfg.max_quantum,
            if auto {
                ", layout auto (content detected: stereo upmix | 5.1 | 7.1)"
            } else {
                ""
            }
        );
        let mut i = self.info.lock().unwrap_or_else(|p| p.into_inner());
        i.gen = gen;
        i.auto = auto;
        i.plan = desc;
        i.plan_warning = plan.kind.is_warning();
        i.rate = rate;
        i.channels = channels;
        i.faults = Some(faults);
        i.build_ms = ms;
        i.last_error = None;
        i.builds += 1;
        drop(i);
        self.last = Some(req);
    }

    fn fail(&mut self, gen: u64, e: String) {
        log!(
            "ERROR",
            "engine build for format gen {gen} FAILED: {e}. Output stays in plain passthrough \
             (counted as 'transitional')"
        );
        let mut i = self.info.lock().unwrap_or_else(|p| p.into_inner());
        i.last_error = Some(e);
    }
}

// ---------------------------------------------------------------- status

#[derive(Default, Clone, Copy)]
struct Recent {
    load_pct: f64,
    max_us: f64,
}

struct StatusCtx {
    cfg: NodeConfig,
    target: Option<String>,
    shared: Arc<Shared>,
    info: Arc<Mutex<WorkerInfo>>,
    recent: Arc<Mutex<Recent>>,
    leases: Arc<Leases>,
    /// `--exit-when-idle` grace, if enabled.
    idle_grace: Option<f64>,
    /// The PipeWire connection is gone (core error / stream error); the node is exiting (D-062).
    pw_lost: AtomicBool,
}

impl StatusCtx {
    fn json(&self) -> String {
        let c = self.shared.counters();
        let i = self.info.lock().unwrap_or_else(|p| p.into_inner());
        let f = i.faults.as_ref().map(|f| f.snapshot()).unwrap_or_default();
        let r = *self.recent.lock().unwrap_or_else(|p| p.into_inner());
        let engine_ok = c.active_gen != 0 && c.active_gen == c.format_gen;
        let state = if !engine_ok {
            "starting"
        } else if c.fatal {
            "fatal"
        } else if c.bypass {
            "bypass"
        } else {
            "running"
        };
        let rate = if c.graph_rate > 0 {
            c.graph_rate
        } else {
            c.engine_rate
        };
        let lat_ms = if rate > 0 {
            c.adapter_latency as f64 * 1e3 / rate as f64
        } else {
            0.0
        };
        let avg = if c.period_ns_sum > 0 {
            c.dsp_ns_sum as f64 * 100.0 / c.period_ns_sum as f64
        } else {
            0.0
        };
        JsonObj::default()
            .str("name", &self.cfg.name)
            .str("state", state)
            .bool("bypass", c.bypass)
            .bool("fatal", c.fatal)
            .bool("dry_active", c.dry_active)
            .str("layout", &i.plan)
            .bool("layout_warning", i.plan_warning)
            .str("layout_mode", self.cfg.layout_name())
            .str(
                "detected",
                // What an auto engine takes the content for; "" for a fixed layout.
                hrtf_core::Detected::from_code(c.detected)
                    .filter(|_| i.auto && engine_ok)
                    .map(|d| d.name())
                    .unwrap_or(""),
            )
            .num("auto_transitions", c.auto_transitions)
            .num("rate", c.engine_rate)
            .num("graph_rate", c.graph_rate)
            .num("block", c.block)
            .num("quantum", c.quantum)
            .num("adapter_latency_samples", c.adapter_latency)
            .float("latency_ms", lat_ms)
            .bool("upmix", self.cfg.upmix)
            .str("upmix_mode", self.cfg.upmix_mode.name())
            .str("upmix_synth", self.cfg.upmix_synth.name())
            .float("pan_center", self.cfg.pan_center)
            .str("room", self.cfg.room_preset().name())
            .float("pinna_strength", self.cfg.pinna.strength)
            .float("pinna_smooth_oct", self.cfg.pinna.smooth_oct)
            .float("pinna_freq_scale", self.cfg.pinna.freq_scale)
            .float("itd_scale", self.cfg.itd_scale)
            .str("headphone", self.cfg.headphone.name())
            .str("output_target", self.target.as_deref().unwrap_or(""))
            .str(
                "pipewire",
                if self.pw_lost.load(Ordering::SeqCst) {
                    "lost"
                } else {
                    "connected"
                },
            )
            .bool("exiting", self.leases.is_closed())
            .num("leases", self.leases.count())
            .float("exit_when_idle_s", self.idle_grace.unwrap_or(0.0))
            .num("cycles", c.cycles)
            .num("transitional", c.transitional)
            .num("no_input", c.no_input)
            .num("no_output", c.no_output)
            .num("oversize", c.oversize)
            .num("swaps", c.swaps)
            .num("quantum_changes", c.quantum_changes)
            .num("fatal_events", c.fatal_events)
            .num("nonfinite_input_blocks", f.nonfinite_input_blocks)
            .num("nonfinite_output_blocks", f.nonfinite_output_blocks)
            .num("internal", f.internal)
            .num("malformed", f.malformed)
            .float("dsp_load_pct", r.load_pct)
            .float("dsp_load_avg_pct", avg)
            .float("dsp_max_us", r.max_us)
            .float("engine_build_ms", i.build_ms)
            .str("build_error", i.last_error.as_deref().unwrap_or(""))
            .finish()
    }
}

/// 1 s monitor: loud logs on every counter that indicates a problem.
struct Monitor {
    prev: Counters,
    prev_faults: hrtf_core::FaultSnapshot,
    prev_lat: u32,
    warned_rate: (u32, u32),
}

impl Monitor {
    fn tick(&mut self, s: &StatusCtx) {
        let c = s.shared.counters();
        let p = self.prev;
        let d = |a: u64, b: u64| a.saturating_sub(b);
        let dsp_ns = d(c.dsp_ns_sum, p.dsp_ns_sum);
        let per_ns = d(c.period_ns_sum, p.period_ns_sum);
        let max_ns = s.shared.take_max();
        {
            let mut r = s.recent.lock().unwrap_or_else(|p| p.into_inner());
            r.load_pct = if per_ns > 0 {
                dsp_ns as f64 * 100.0 / per_ns as f64
            } else {
                0.0
            };
            r.max_us = max_ns as f64 / 1e3;
        }
        let warn = |what: &str, n: u64| {
            if n > 0 {
                log!(
                    "WARN",
                    "{n} {what} in the last second (total since start in status)"
                );
            }
        };
        warn(
            "cycles without a matching engine (plain passthrough)",
            d(c.transitional, p.transitional),
        );
        warn("cycles without an input buffer", d(c.no_input, p.no_input));
        warn(
            "cycles without an output buffer",
            d(c.no_output, p.no_output),
        );
        warn(
            "cycles above max_quantum (output MUTED)",
            d(c.oversize, p.oversize),
        );
        if c.fatal_events > p.fatal_events {
            log!(
                "ERROR",
                "core FATAL fault: automatic bypass latched (plain passthrough). \
                 `hrtfctl` reset or a format change rebuilds the engine"
            );
        }
        if c.swaps > p.swaps {
            log!(
                "info",
                "engine swapped in (gen {}), fading in",
                c.active_gen
            );
        }
        if c.detected != p.detected && c.detected != 0 {
            if let Some(d) = hrtf_core::Detected::from_code(c.detected) {
                log!(
                    "info",
                    "auto layout: content detected as {} ({} mode changes since the engine started)",
                    d.name(),
                    c.auto_transitions
                );
            }
        }
        if c.quantum != p.quantum && c.quantum != 0 {
            log!("info", "quantum {} (block {})", c.quantum, c.block);
        }
        if c.adapter_latency != self.prev_lat {
            let rate = c.graph_rate.max(1) as f64;
            if c.adapter_latency > 0 {
                log!(
                    "WARN",
                    "quantum {} is not a multiple of block {}: block adapter adds {} samples \
                     ({:.2} ms) of latency. Set [node] block <= the quantum to avoid it",
                    c.quantum,
                    c.block,
                    c.adapter_latency,
                    c.adapter_latency as f64 * 1e3 / rate
                );
            } else {
                log!("info", "block adapter latency 0 samples");
            }
            self.prev_lat = c.adapter_latency;
        }
        if let Some(f) = s
            .info
            .lock()
            .ok()
            .and_then(|i| i.faults.as_ref().map(|f| f.snapshot()))
        {
            let q = self.prev_faults;
            if f.nonfinite_input_blocks > q.nonfinite_input_blocks {
                log!(
                    "WARN",
                    "{} blocks with NaN/Inf INPUT (zeroed by the core)",
                    f.nonfinite_input_blocks - q.nonfinite_input_blocks
                );
            }
            if f.nonfinite_output_blocks > q.nonfinite_output_blocks {
                log!(
                    "WARN",
                    "{} blocks overflowed to non-finite output (zeroed, state reset)",
                    f.nonfinite_output_blocks - q.nonfinite_output_blocks
                );
            }
            self.prev_faults = f;
        }
        if c.engine_rate != 0
            && c.graph_rate != 0
            && c.graph_rate != c.engine_rate
            && self.warned_rate != (c.graph_rate, c.engine_rate)
        {
            log!(
                "WARN",
                "graph rate {} Hz != negotiated {} Hz: PipeWire's adapter resamples around \
                 this node. Requesting renegotiation at the graph rate",
                c.graph_rate,
                c.engine_rate
            );
            self.warned_rate = (c.graph_rate, c.engine_rate);
        }
        self.prev = c;
    }
}

// ---------------------------------------------------------------- RT callbacks

/// Latest queued buffer of `s` (older ones recycled), or null.
///
/// # Safety
/// `s` must be a live stream; call only from its data-loop callbacks.
unsafe fn dequeue_latest(s: *mut pw::sys::pw_stream) -> *mut pw::sys::pw_buffer {
    let mut last: *mut pw::sys::pw_buffer = ptr::null_mut();
    loop {
        let b = pw::sys::pw_stream_dequeue_buffer(s);
        if b.is_null() {
            return last;
        }
        if !last.is_null() {
            pw::sys::pw_stream_queue_buffer(s, last);
        }
        last = b;
    }
}

struct PlayData {
    rt: RtState,
    capture: *mut pw::sys::pw_stream,
    shared: Arc<Shared>,
    last_frames: usize,
}

/// The real-time cycle: capture buffer in, playback buffer out.
///
/// # Safety
/// Called only from the playback stream's process callback; `play` and `d.capture`
/// are live streams of this process.
unsafe fn playback_process(play: *mut pw::sys::pw_stream, d: &mut PlayData) {
    let inb = dequeue_latest(d.capture);
    let outb = pw::sys::pw_stream_dequeue_buffer(play);
    if outb.is_null() {
        Shared::bump(&d.shared.no_output);
        if !inb.is_null() {
            pw::sys::pw_stream_queue_buffer(d.capture, inb);
        }
        return;
    }
    let ob = &mut *(*outb).buffer;
    let n_out = ob.n_datas as usize;
    let mut out_max = usize::MAX;
    for i in 0..n_out {
        let od = &*ob.datas.add(i);
        out_max = out_max.min(if od.data.is_null() {
            0
        } else {
            od.maxsize as usize / 4
        });
    }
    if n_out == 0 {
        out_max = 0;
    }
    // Inputs.
    let mut ins: [&[f32]; MAX_PLANES] = [&[]; MAX_PLANES];
    let mut n_in = 0usize;
    let mut frames = usize::MAX;
    if !inb.is_null() {
        let ib = &*(*inb).buffer;
        n_in = (ib.n_datas as usize).min(MAX_PLANES);
        for (i, slot) in ins.iter_mut().enumerate().take(n_in) {
            let id = &*ib.datas.add(i);
            if id.data.is_null() || id.chunk.is_null() {
                frames = 0;
                continue;
            }
            let ch = &*id.chunk;
            let offs = (ch.offset as usize).min(id.maxsize as usize);
            let size = (ch.size as usize).min(id.maxsize as usize - offs);
            let n = size / 4;
            frames = frames.min(n);
            *slot = std::slice::from_raw_parts((id.data as *const u8).add(offs) as *const f32, n);
        }
    }
    if inb.is_null() || n_in == 0 || frames == usize::MAX {
        Shared::bump(&d.shared.no_input);
        let req = (*outb).requested as usize;
        frames = if req > 0 { req } else { d.last_frames };
        n_in = 0;
    }
    let frames = frames.min(out_max);
    d.last_frames = frames;
    // Graph clock for the load figure and the rate check (RT-safe query).
    let mut t: pw::sys::pw_time = std::mem::zeroed();
    let mut period_ns = 0u64;
    if pw::sys::pw_stream_get_time_n(play, &mut t, std::mem::size_of::<pw::sys::pw_time>()) == 0
        && t.rate.num == 1
        && t.rate.denom > 0
    {
        d.shared.graph_rate.store(t.rate.denom, Ordering::Relaxed);
        period_ns = frames as u64 * 1_000_000_000 / t.rate.denom as u64;
    }
    // Outputs: plane 0 = L, plane 1 = R, others zero.
    let plane = |i: usize| -> &mut [f32] {
        let od = &mut *ob.datas.add(i);
        std::slice::from_raw_parts_mut(od.data as *mut f32, frames)
    };
    if n_out >= 2 && frames > 0 {
        let (l, r) = (plane(0), plane(1));
        if n_in > 0 {
            d.rt.process(&ins[..n_in], frames, l, r, period_ns);
        } else {
            l.fill(0.0);
            r.fill(0.0);
        }
        for i in 2..n_out {
            plane(i).fill(0.0);
        }
    } else if frames > 0 {
        for i in 0..n_out {
            plane(i).fill(0.0);
        }
        Shared::bump(&d.shared.no_output);
    }
    for i in 0..n_out {
        let od = &mut *ob.datas.add(i);
        if !od.chunk.is_null() {
            (*od.chunk).offset = 0;
            (*od.chunk).stride = 4;
            (*od.chunk).size = (frames * 4) as u32;
        }
    }
    if !inb.is_null() {
        pw::sys::pw_stream_queue_buffer(d.capture, inb);
    }
    pw::sys::pw_stream_queue_buffer(play, outb);
}

// ---------------------------------------------------------------- main

fn run(opts: Opts) -> Result<(), String> {
    let cfg = opts.cfg;
    let target = match cfg.target.as_deref() {
        Some("@previous") => {
            let t = previous_default_sink();
            match &t {
                Some(n) => log!("info", "output target @previous = {n}"),
                None => log!(
                    "WARN",
                    "output target @previous: no previous default sink recorded; \
                     the session manager chooses"
                ),
            }
            t
        }
        other => other.map(str::to_string),
    };
    let mut cfg = cfg;
    cfg.hrir = cfg.resolve_hrir()?;
    if cfg.hrir_raw.is_some() {
        log!("info", "HRIR {}", cfg.hrir.display());
    }
    let leases = Arc::new(Leases::default());
    let shared = Arc::new(Shared::default());
    shared.bypass.store(cfg.bypass, Ordering::Relaxed);
    let to_rt = Arc::new(Mailbox::<Engine>::default());
    let from_rt = Arc::new(Mailbox::<Engine>::default());
    let info = Arc::new(Mutex::new(WorkerInfo::default()));
    let (tx, rx) = mpsc::channel::<Req>();
    let worker = Worker {
        cfg: cfg.clone(),
        to_rt: Arc::clone(&to_rt),
        from_rt: Arc::clone(&from_rt),
        shared: Arc::clone(&shared),
        info: Arc::clone(&info),
        hrtf: HashMap::new(),
        last: None,
    };
    // Pre-load the HRIR at the most likely rate so the first format builds fast.
    let worker_thread = std::thread::Builder::new()
        .name("hrtf-setup".into())
        .spawn(move || worker.run(rx))
        .map_err(|e| e.to_string())?;
    let status = Arc::new(StatusCtx {
        cfg: cfg.clone(),
        target: target.clone(),
        shared: Arc::clone(&shared),
        info: Arc::clone(&info),
        recent: Arc::new(Mutex::new(Recent::default())),
        leases: Arc::clone(&leases),
        idle_grace: opts.exit_when_idle,
        pw_lost: AtomicBool::new(false),
    });

    // Control socket.
    let sock_path = cfg.socket_path();
    let control::Bound {
        listener,
        guard: _sock_guard,
    } = control::bind(&sock_path)?;
    {
        let serve_leases = Arc::clone(&leases);
        let st = Arc::clone(&status);
        let tx = Mutex::new(tx.clone());
        let handler: control::Handler = Arc::new(move |req: &str| {
            let mut w = req.split_whitespace();
            match (w.next(), w.next(), w.next()) {
                (Some("ping"), None, _) => "pong".into(),
                (Some("status"), None, _) => st.json(),
                (Some("bypass"), Some(a), None) => {
                    let b = &st.shared.bypass;
                    let v = match a {
                        "on" => true,
                        "off" => false,
                        "toggle" => !b.load(Ordering::Relaxed),
                        _ => return format!("error: bypass {a}: on|off|toggle"),
                    };
                    b.store(v, Ordering::Relaxed);
                    log!(
                        "info",
                        "bypass {} (control socket)",
                        if v { "ON" } else { "off" }
                    );
                    let fatal = st.shared.fatal.load(Ordering::Relaxed);
                    format!(
                        "ok bypass={}{}",
                        if v { "on" } else { "off" },
                        if fatal && !v {
                            " (core fault latched: still bypassed until reset)"
                        } else {
                            ""
                        }
                    )
                }
                (Some("reset"), None, _) => {
                    let ok = tx
                        .lock()
                        .map(|t| t.send(Req::Rebuild).is_ok())
                        .unwrap_or(false);
                    log!("info", "engine rebuild requested (control socket)");
                    if ok {
                        "ok rebuilding".into()
                    } else {
                        "error: setup thread gone".into()
                    }
                }
                _ => format!(
                    "error: unknown request '{req}' (ping|status|bypass on|off|toggle|reset|lease)"
                ),
            }
        });
        std::thread::Builder::new()
            .name("hrtf-control".into())
            .spawn(move || control::serve(listener, handler, serve_leases))
            .map_err(|e| e.to_string())?;
    }
    log!("info", "control socket {}", sock_path.display());

    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(|e| e.to_string())?;
    let context = pw::context::ContextRc::new(&mainloop, None).map_err(|e| e.to_string())?;
    let core = context
        .connect_rc(None)
        .map_err(|e| format!("connect to PipeWire: {e}"))?;
    // Core loss / error (D-062): PipeWire going away must not leave a zombie node that
    // still answers `status`. Close leases, mark lost, exit non-zero.
    let lost_st = Arc::clone(&status);
    let lost_ml = mainloop.clone();
    let _core_listener = core
        .add_listener_local()
        .error(move |id, _seq, res, msg| {
            // id 0 = the core proxy itself; -EPIPE / -ECONNRESET = the connection died.
            if id == 0 && (res == -32 || res == -104) {
                connection_lost(&lost_st, &lost_ml, &format!("core error {res}: {msg}"));
            } else {
                log!("WARN", "PipeWire error on object {id}: {res} {msg}");
            }
        })
        .register();
    // Registry (D-090): track Link objects so the idle exit can see streams still linked to
    // our capture node (link id -> (output node, input node)).
    let links: Rc<RefCell<HashMap<u32, (u32, u32)>>> = Rc::default();
    let registry = core
        .get_registry_rc()
        .map_err(|e| format!("registry: {e}"))?;
    let (l_add, l_del) = (Rc::clone(&links), Rc::clone(&links));
    let _reg_listener = registry
        .add_listener_local()
        .global(move |g| {
            if g.type_ != pw::types::ObjectType::Link {
                return;
            }
            let num = |k: &str| {
                g.props
                    .and_then(|p| p.get(k))
                    .and_then(|v| v.parse::<u32>().ok())
            };
            if let (Some(o), Some(i)) = (num("link.output.node"), num("link.input.node")) {
                l_add.borrow_mut().insert(g.id, (o, i));
            }
        })
        .global_remove(move |id| {
            l_del.borrow_mut().remove(&id);
        })
        .register();
    let group = format!("hrtf-linux-{}-{}", std::process::id(), cfg.name);
    let positions = chmap::positions_for(cfg.layout);
    let pos_str: Vec<&str> = positions.iter().map(|&p| chmap::pos_name(p)).collect();
    let fq = opts.force_quantum.map(|q| q.to_string());

    let mut cp = pw::properties::PropertiesBox::new();
    cp.insert("media.class", "Audio/Sink");
    cp.insert("node.name", cfg.name.as_str());
    cp.insert("node.description", cfg.description.as_str());
    cp.insert("node.group", group.as_str());
    cp.insert("node.link-group", group.as_str());
    cp.insert("node.virtual", "true");
    // Low session priority: never becomes the default sink by itself (hrtfctl on sets it).
    cp.insert("priority.session", "1");
    cp.insert("audio.channels", positions.len().to_string());
    cp.insert("audio.position", pos_str.join(","));
    if let Some(q) = &fq {
        cp.insert("node.force-quantum", q.as_str());
    }
    let mut pp = pw::properties::PropertiesBox::new();
    pp.insert("media.class", "Stream/Output/Audio");
    pp.insert("media.type", "Audio");
    pp.insert("media.category", "Playback");
    pp.insert("node.name", format!("{}.output", cfg.name));
    pp.insert("node.description", format!("{} output", cfg.description));
    pp.insert("node.group", group.as_str());
    pp.insert("node.link-group", group.as_str());
    pp.insert("stream.dont-remix", "true");
    pp.insert("audio.channels", "2");
    pp.insert("audio.position", "FL,FR");
    let autoconnect_out = target.as_deref() != Some("none");
    match target.as_deref() {
        Some("none") => pp.insert("node.autoconnect", "false"),
        Some(t) => pp.insert("target.object", t),
        None => {}
    }
    if let Some(q) = &fq {
        pp.insert("node.force-quantum", q.as_str());
    }
    let capture = StreamRc::new(core.clone(), "hrtf-capture", cp).map_err(|e| e.to_string())?;
    let playback = StreamRc::new(core.clone(), "hrtf-playback", pp).map_err(|e| e.to_string())?;
    let cap_ptr = capture.as_raw_ptr();
    let play_ptr = playback.as_raw_ptr();

    // Capture: trigger the playback stream (which does all the work).
    let cap_trig = play_ptr as usize;
    let cap_self = cap_ptr as usize;
    let cap_shared = Arc::clone(&shared);
    let cap_tx = tx.clone();
    // Pre-build the engine for the advertised layout at the graph's usual rate, so the
    // first negotiation (normally identical) needs no rebuild and no passthrough phase.
    let pre_rate = default_clock_rate();
    let pre_key = (pre_rate, positions.len(), positions.to_vec());
    let pre_gen = shared.format_gen.fetch_add(1, Ordering::AcqRel) + 1;
    let _ = tx.send(Req::Format {
        gen: pre_gen,
        rate: pre_rate,
        channels: positions.len(),
        positions: positions.to_vec(),
    });
    let cap_key = std::cell::RefCell::new(Some(pre_key));
    let cap_status = Arc::clone(&status);
    let cap_lost_st = Arc::clone(&status);
    let cap_lost_ml = mainloop.clone();
    let play_lost_st = Arc::clone(&status);
    let play_lost_ml = mainloop.clone();
    let _cap_listener = capture
        .add_local_listener::<()>()
        .process(move |_s: &Stream, _| {
            // SAFETY: both streams outlive their listeners (dropped at the end of run).
            unsafe {
                if pw::sys::pw_stream_trigger_process(cap_trig as *mut pw::sys::pw_stream) < 0 {
                    // Playback not ready: recycle capture buffers.
                    let c = cap_self as *mut pw::sys::pw_stream;
                    let b = dequeue_latest(c);
                    if !b.is_null() {
                        pw::sys::pw_stream_queue_buffer(c, b);
                    }
                    Shared::bump(&cap_shared.no_output);
                }
            }
        })
        .param_changed(move |_s, _, id, param| {
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            let sh = &cap_status.shared;
            // Format cleared (suspend / unlink): keep the engine. The RT thread is not
            // called without a format, and the next negotiation is usually identical.
            let Some(info) = param.and_then(parse_format) else {
                log!("info", "capture format cleared (engine kept)");
                return;
            };
            let ch = info.channels() as usize;
            let pos: Vec<u32> = info.position()[..ch.min(64)].to_vec();
            let key = (info.rate(), ch, pos.clone());
            let names = pos
                .iter()
                .map(|&p| chmap::pos_name(p))
                .collect::<Vec<_>>()
                .join(" ");
            if cap_key.borrow().as_ref() == Some(&key) {
                log!(
                    "info",
                    "capture negotiated: {} Hz, {ch} ch [{names}] (unchanged, engine kept)",
                    info.rate()
                );
                return;
            }
            *cap_key.borrow_mut() = Some(key);
            let gen = sh.format_gen.fetch_add(1, Ordering::AcqRel) + 1;
            log!(
                "info",
                "capture negotiated: {} Hz, {ch} ch [{names}], format gen {gen}",
                info.rate()
            );
            let _ = cap_tx.send(Req::Format {
                gen,
                rate: info.rate(),
                channels: ch,
                positions: pos,
            });
        })
        .state_changed(move |_, _, old, new| {
            log!("info", "capture {old:?} -> {new:?}");
            stream_state_lost("capture", &old, &new, &cap_lost_st, &cap_lost_ml);
        })
        .register()
        .map_err(|e| e.to_string())?;

    let play_data = PlayData {
        rt: RtState::new(
            Arc::clone(&to_rt),
            Arc::clone(&from_rt),
            Arc::clone(&shared),
            cfg.measure,
        ),
        capture: cap_ptr,
        shared: Arc::clone(&shared),
        last_frames: 0,
    };
    let _play_listener = playback
        .add_local_listener_with_user_data(play_data)
        .process(move |s: &Stream, d: &mut PlayData| {
            // SAFETY: see `playback_process`.
            unsafe { playback_process(s.as_raw_ptr(), d) }
        })
        .param_changed(|_s, _, id, param| {
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            if let Some(info) = param.and_then(parse_format) {
                log!(
                    "info",
                    "playback negotiated: {} Hz, {} ch",
                    info.rate(),
                    info.channels()
                );
            }
        })
        .state_changed(move |_, _, old, new| {
            log!("info", "playback {old:?} -> {new:?}");
            stream_state_lost("playback", &old, &new, &play_lost_st, &play_lost_ml);
        })
        .register()
        .map_err(|e| e.to_string())?;

    // Connect playback first so it is active before capture triggers it (as
    // module-loopback does).
    let fl_fr = [chmap::FL, chmap::FR];
    let pb = format_pod(2, &fl_fr, 0);
    let mut pbp = [spa::pod::Pod::from_bytes(&pb).ok_or("pod")?];
    let mut pflags = StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS | StreamFlags::TRIGGER;
    if autoconnect_out {
        pflags |= StreamFlags::AUTOCONNECT;
    }
    playback
        .connect(spa::utils::Direction::Output, None, pflags, &mut pbp)
        .map_err(|e| format!("playback connect: {e}"))?;
    let cb = format_pod(positions.len() as u32, positions, 0);
    let mut cbp = [spa::pod::Pod::from_bytes(&cb).ok_or("pod")?];
    capture
        .connect(
            spa::utils::Direction::Input,
            None,
            StreamFlags::AUTOCONNECT
                | StreamFlags::MAP_BUFFERS
                | StreamFlags::RT_PROCESS
                | StreamFlags::from_bits_retain(pw::sys::pw_stream_flags_PW_STREAM_FLAG_ASYNC),
            &mut cbp,
        )
        .map_err(|e| format!("capture connect: {e}"))?;
    log!(
        "info",
        "node '{}' ({}) up: sink {} [{}], block {}, bypass {}, output target {}",
        cfg.name,
        cfg.description,
        cfg.layout_name(),
        pos_str.join(" "),
        cfg.block,
        cfg.bypass,
        target.as_deref().unwrap_or("(session manager)")
    );

    // Monitor timer + rate renegotiation.
    let mon_status = Arc::clone(&status);
    let mon_capture = capture.clone();
    let mon_layout = cfg.layout;
    let monitor = std::cell::RefCell::new(Monitor {
        prev: Counters::default(),
        prev_faults: Default::default(),
        prev_lat: 0,
        warned_rate: (0, 0),
    });
    let idle = opts.exit_when_idle.map(|g| {
        log!("info", "exit-when-idle: grace {g} s (D-050)");
        std::cell::RefCell::new(IdleTracker::new(g))
    });
    let started = Instant::now();
    let idle_ml = mainloop.clone();
    let mon_links = Rc::clone(&links);
    let hint_links = Rc::clone(&links);
    let hint_capture = capture.clone();
    // Consecutive 1 s ticks without a stream linked to the sink (auto layout hint).
    let unlinked_ticks = std::cell::Cell::new(0u32);
    let timer = mainloop.loop_().add_timer(move |_| {
        let mut monitor = monitor.borrow_mut();
        let before = monitor.warned_rate;
        // Auto layout (D-251): once no other node has been linked to the sink for two
        // ticks, the engine may fall back to stereo at the next silence without the long
        // wait. Only a hint: the RT thread reads one atomic.
        {
            let cap_id = hint_capture.node_id();
            let linked = hint_links
                .borrow()
                .values()
                .any(|&(out, inp)| inp == cap_id && out != cap_id);
            let n = if linked {
                0
            } else {
                unlinked_ticks.get().saturating_add(1)
            };
            unlinked_ticks.set(n);
            mon_status
                .shared
                .no_streams
                .store(n >= 2, Ordering::Relaxed);
        }
        // The idle clock only runs once an engine is built (a slow HRIR prepare must not
        // count as idleness while the wrapper is still waiting), capped at 60 s.
        let engine_up = mon_status
            .info
            .lock()
            .map(|i| i.build_ms > 0.0)
            .unwrap_or(true);
        if let Some(idle) = idle
            .as_ref()
            .filter(|_| engine_up || started.elapsed().as_secs() >= 60)
        {
            // Only leases count (D-060): RT cycles tick with or without audio. The close
            // is atomic with lease acquisition, so a lease that lands now keeps the node.
            let n = mon_status.leases.count();
            // Streams from other nodes still linked to our capture ports (D-090). Our own
            // playback stream only has output links, so it never matches.
            let cap_id = mon_capture.node_id();
            let linked = mon_links
                .borrow()
                .values()
                .any(|&(out, inp)| inp == cap_id && out != cap_id);
            let v = idle.borrow_mut().tick(started.elapsed(), n, linked);
            if v != Verdict::Stay && mon_status.leases.close_if_idle() {
                if v == Verdict::CeilingExit {
                    log!(
                        "ERROR",
                        "exit-when-idle: no lease for {} s but a stream is still linked to the \
                         capture node; exiting anyway (its audio falls back to the default sink, \
                         or goes silent if it cannot be moved)",
                        hrtf_pw::lease::LINKED_CEILING.as_secs()
                    );
                } else {
                    log!(
                        "info",
                        "exit-when-idle: no lease and no linked stream for {:.1} s, exiting",
                        mon_status.idle_grace.unwrap_or(0.0)
                    );
                }
                idle_ml.quit();
            }
        }
        monitor.tick(&mon_status);
        if monitor.warned_rate != before {
            let rate = monitor.warned_rate.0;
            let pos = chmap::positions_for(mon_layout);
            let pod = format_pod(pos.len() as u32, pos, rate);
            if let Some(p) = spa::pod::Pod::from_bytes(&pod) {
                let r = mon_capture.update_params(&mut [p]);
                log!("info", "renegotiation request at {rate} Hz: {r:?}");
            }
        }
    });
    let _ = timer.update_timer(Some(Duration::from_secs(1)), Some(Duration::from_secs(1)));
    let (ml, st) = (mainloop.clone(), Arc::clone(&status));
    let _s1 = mainloop
        .loop_()
        .add_signal_local(pw::loop_::Signal::TERM, move || {
            st.leases.close();
            ml.quit()
        });
    let (ml, st) = (mainloop.clone(), Arc::clone(&status));
    let _s2 = mainloop
        .loop_()
        .add_signal_local(pw::loop_::Signal::INT, move || {
            st.leases.close();
            ml.quit()
        });

    mainloop.run();

    log!("info", "shutting down");
    let _ = capture.disconnect();
    let _ = playback.disconnect();
    drop(timer);
    let _ = tx.send(Req::Quit);
    let _ = worker_thread.join();
    if status.pw_lost.load(Ordering::SeqCst) {
        return Err("PipeWire connection lost".into());
    }
    Ok(())
}

/// The PipeWire connection is gone: refuse new leases, flag it in `status`, stop the loop.
fn connection_lost(st: &StatusCtx, ml: &pw::main_loop::MainLoopRc, why: &str) {
    if st.leases.is_closed() {
        return; // already exiting (idle / signal): the streams' own disconnect is not a loss
    }
    st.leases.close();
    if !st.pw_lost.swap(true, Ordering::SeqCst) {
        log!("ERROR", "PipeWire connection lost ({why}); exiting");
    }
    ml.quit();
}

/// A stream entering Error, or dropping back to Unconnected after having connected,
/// means the connection (or the stream) is dead.
fn stream_state_lost(
    which: &str,
    old: &pw::stream::StreamState,
    new: &pw::stream::StreamState,
    st: &StatusCtx,
    ml: &pw::main_loop::MainLoopRc,
) {
    use pw::stream::StreamState as S;
    match new {
        S::Error(e) => connection_lost(st, ml, &format!("{which} stream error: {e}")),
        S::Unconnected if !matches!(old, S::Unconnected) => {
            connection_lost(st, ml, &format!("{which} stream unconnected"))
        }
        _ => {}
    }
}

fn main() -> ExitCode {
    let opts = match parse_args() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("hrtf-pw: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(opts) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log!("ERROR", "{e}");
            ExitCode::from(1)
        }
    }
}
