//! Node configuration from `hrtf.toml` (sections `[hrtf]`, `[render]`, `[headphone]`, `[node]`).
//! Unknown keys in those sections are errors (typos must not be silently ignored);
//! other sections (`[routing]`, M3) are ignored here.

use hrtf_core::{HeadphoneType, Layout, PinnaParams, RoomParams, RoomPreset, UpmixMode};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct NodeConfig {
    /// `.hrir` file (D-005). Relative paths from the config file are first joined with the
    /// config file's directory; `resolve_hrir` then applies the search order (D-064).
    pub hrir: PathBuf,
    /// The path exactly as written in the config (`sofa`/`hrir` key), if any.
    pub hrir_raw: Option<PathBuf>,
    /// Directory of the config file the path came from.
    pub base: Option<PathBuf>,
    pub upmix: bool,
    pub lf_crossover_hz: f64,
    pub lfe_gain_db: f64,
    /// `[render] upmix_mode`: auto (default) | relocate | passthrough. Read at node start only.
    pub upmix_mode: UpmixMode,
    /// `[render] upmix_synth`: xfade (default, D-200: per-bin gains crossfaded on consistent
    /// frames + junction match) | bin (the pre-D-200 per-bin synthesis, block-edge crackle) |
    /// bank (opt-in, no crackle, ~1.85x CPU, weaker on mixtures; D-140). Read at node start only.
    pub upmix_synth: hrtf_core::UpmixSynth,
    /// `[render] pan_center` (D-240): centre slope of the stereo pan image law, 0.25..=1.0,
    /// default 0.5 (a mild level pan stays a mild offset); 1.0 = the pre-D-240 law. Hard pans
    /// reach +-90 deg for every value. Read at node start only.
    pub pan_center: f64,
    /// `[render] room` (D-110..D-112): None = not given (the headphone class decides).
    pub room: Option<RoomPreset>,
    /// `[render] room_<param>` overrides, applied in order to the effective preset.
    pub room_overrides: Vec<(String, f64)>,
    /// `[render] pinna_strength` / `pinna_smooth_oct` (D-130) / `pinna_freq_scale`
    /// (D-163): setup-time HRIR transform, default identity (1.0). Read at node start only
    /// (no hot reload).
    pub pinna: PinnaParams,
    /// `[render] itd_scale` (D-160): setup-time ITD scaling, default 1.0 (identity).
    pub itd_scale: f64,
    /// `[headphone] type`.
    pub headphone: HeadphoneType,
    pub name: String,
    pub description: String,
    /// Channel layout the sink advertises.
    pub layout: Layout,
    /// `[node] layout = "auto"` (D-250): the sink advertises 7.1 (`layout` is then
    /// `Surround71`) and the renderer decides from the signal whether the content is
    /// stereo (stereo upmix), 5.1 or 7.1 (`hrtf_core::auto`).
    pub auto_layout: bool,
    /// Core block B (power of two, 16..=8192).
    pub block: usize,
    pub bypass: bool,
    /// Largest quantum preallocated for (PipeWire's hard limit is 8192).
    pub max_quantum: usize,
    pub fade_ms: f64,
    /// Output target: None = session manager decides; Some("none") = do not
    /// autoconnect (tests link by hand); Some(name) = `target.object`.
    pub target: Option<String>,
    /// Control socket path override (default `$XDG_RUNTIME_DIR/hrtf-linux/<name>.sock`).
    pub socket: Option<PathBuf>,
    /// Grace period for `--exit-when-idle`, seconds (D-050).
    pub idle_grace_s: f64,
    /// Measure DSP time per cycle (two vDSO clock reads per cycle).
    pub measure: bool,
}

impl Default for NodeConfig {
    fn default() -> Self {
        NodeConfig {
            hrir: hrtf_core::default_hrir_path(),
            hrir_raw: None,
            base: None,
            upmix: true,
            lf_crossover_hz: 250.0,
            lfe_gain_db: -6.0,
            upmix_mode: UpmixMode::default(),
            upmix_synth: hrtf_core::UpmixSynth::default(),
            pan_center: hrtf_core::UpmixParams::default().pan_center,
            room: None,
            room_overrides: Vec::new(),
            pinna: PinnaParams::default(),
            itd_scale: 1.0,
            headphone: HeadphoneType::None,
            name: "hrtf.sink".into(),
            description: "HRTF Spatial Audio".into(),
            layout: Layout::Stereo,
            auto_layout: false,
            block: 128,
            bypass: false,
            max_quantum: 8192,
            fade_ms: 10.0,
            target: None,
            socket: None,
            idle_grace_s: crate::lease::DEFAULT_GRACE_S,
            measure: true,
        }
    }
}

fn want_str<'a>(v: &'a toml::Value, k: &str) -> Result<&'a str, String> {
    v.as_str().ok_or_else(|| format!("{k}: expected a string"))
}
fn want_bool(v: &toml::Value, k: &str) -> Result<bool, String> {
    v.as_bool()
        .ok_or_else(|| format!("{k}: expected true/false"))
}
fn want_f64(v: &toml::Value, k: &str) -> Result<f64, String> {
    match v {
        toml::Value::Float(f) => Ok(*f),
        toml::Value::Integer(i) => Ok(*i as f64),
        _ => Err(format!("{k}: expected a number")),
    }
}
fn want_usize(v: &toml::Value, k: &str) -> Result<usize, String> {
    match v.as_integer() {
        Some(i) if i >= 0 => Ok(i as usize),
        _ => Err(format!("{k}: expected a non-negative integer")),
    }
}

impl NodeConfig {
    /// Parse TOML text; `base` = directory relative paths resolve against.
    pub fn parse(text: &str, base: &Path) -> Result<Self, String> {
        let t: toml::Table = text.parse().map_err(|e| format!("TOML: {e}"))?;
        let mut c = NodeConfig::default();
        let section = |name: &str| -> Result<Option<&toml::Table>, String> {
            match t.get(name) {
                None => Ok(None),
                Some(toml::Value::Table(s)) => Ok(Some(s)),
                Some(_) => Err(format!("[{name}] must be a table")),
            }
        };
        if let Some(s) = section("hrtf")? {
            for (k, v) in s {
                match k.as_str() {
                    "sofa" | "hrir" => {
                        let p = PathBuf::from(want_str(v, k)?);
                        c.hrir = if p.is_relative() {
                            base.join(&p)
                        } else {
                            p.clone()
                        };
                        c.hrir_raw = Some(p);
                        c.base = Some(base.to_path_buf());
                    }
                    _ => return Err(format!("[hrtf] unknown key '{k}'")),
                }
            }
        }
        if let Some(s) = section("render")? {
            for (k, v) in s {
                match k.as_str() {
                    "upmix" => c.upmix = want_bool(v, k)?,
                    "lf_crossover_hz" => c.lf_crossover_hz = want_f64(v, k)?,
                    "lfe_gain_db" => c.lfe_gain_db = want_f64(v, k)?,
                    "upmix_mode" => {
                        let m = want_str(v, k)?;
                        c.upmix_mode = UpmixMode::parse(m).ok_or_else(|| {
                            format!("[render] upmix_mode '{m}': auto|relocate|passthrough")
                        })?;
                    }
                    "upmix_synth" => {
                        let m = want_str(v, k)?;
                        c.upmix_synth = hrtf_core::UpmixSynth::parse(m)
                            .ok_or_else(|| format!("[render] upmix_synth '{m}': xfade|bin|bank"))?;
                    }
                    "pan_center" => {
                        let x = want_f64(v, k)?;
                        if !(0.25..=1.0).contains(&x) {
                            return Err(format!("[render] pan_center {x}: must be in 0.25..=1.0"));
                        }
                        c.pan_center = x;
                    }
                    "room" => {
                        let r = want_str(v, k)?;
                        c.room = Some(RoomPreset::parse(r).ok_or_else(|| {
                            format!("[render] room '{r}': off|light|medium|custom")
                        })?);
                    }
                    "pinna_strength" => c.pinna.strength = want_f64(v, k)?,
                    "pinna_smooth_oct" => c.pinna.smooth_oct = want_f64(v, k)?,
                    "pinna_freq_scale" => c.pinna.freq_scale = want_f64(v, k)?,
                    "itd_scale" => c.itd_scale = want_f64(v, k)?,
                    _ if k.starts_with("room_")
                        && RoomParams::KEYS.contains(&&k["room_".len()..]) =>
                    {
                        c.room_overrides
                            .push((k["room_".len()..].to_string(), want_f64(v, k)?));
                    }
                    _ => return Err(format!("[render] unknown key '{k}'")),
                }
            }
        }
        if let Some(s) = section("headphone")? {
            for (k, v) in s {
                match k.as_str() {
                    "type" => {
                        let h = want_str(v, k)?;
                        c.headphone = HeadphoneType::parse(h)
                            .ok_or_else(|| format!("[headphone] type '{h}': none|open|closed"))?;
                    }
                    _ => return Err(format!("[headphone] unknown key '{k}'")),
                }
            }
        }
        if let Some(s) = section("node")? {
            for (k, v) in s {
                match k.as_str() {
                    "name" => c.name = want_str(v, k)?.to_string(),
                    "description" => c.description = want_str(v, k)?.to_string(),
                    "layout" => {
                        let l = want_str(v, k)?;
                        c.set_layout(l).map_err(|e| format!("[node] {e}"))?;
                    }
                    "block" => c.block = want_usize(v, k)?,
                    "bypass" => c.bypass = want_bool(v, k)?,
                    "max_quantum" => c.max_quantum = want_usize(v, k)?,
                    "fade_ms" => c.fade_ms = want_f64(v, k)?,
                    "target" => {
                        let s = want_str(v, k)?;
                        c.target = if s.is_empty() {
                            None
                        } else {
                            Some(s.to_string())
                        };
                    }
                    "socket" => c.socket = Some(PathBuf::from(want_str(v, k)?)),
                    "idle_grace_s" => c.idle_grace_s = want_f64(v, k)?,
                    "measure" => c.measure = want_bool(v, k)?,
                    _ => return Err(format!("[node] unknown key '{k}'")),
                }
            }
        }
        c.validate()?;
        Ok(c)
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let base = path.parent().unwrap_or(Path::new("."));
        NodeConfig::parse(&text, base).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// `stereo|mono|5.1|7.1`, or `auto` (7.1 sink + content detection, D-250).
    pub fn set_layout(&mut self, l: &str) -> Result<(), String> {
        if l == "auto" {
            self.layout = Layout::Surround71;
            self.auto_layout = true;
        } else {
            self.layout = Layout::parse(l)
                .ok_or_else(|| format!("layout '{l}': auto|stereo|mono|5.1|7.1"))?;
            self.auto_layout = false;
        }
        Ok(())
    }

    /// The configured `layout` value as written (`auto` or the fixed layout's name).
    pub fn layout_name(&self) -> &'static str {
        if self.auto_layout {
            "auto"
        } else {
            self.layout.name()
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(16..=8192).contains(&self.block) || !self.block.is_power_of_two() {
            return Err(format!(
                "block {} must be a power of two in 16..=8192",
                self.block
            ));
        }
        if self.max_quantum < self.block || self.max_quantum > 65536 {
            return Err(format!(
                "max_quantum {} must be >= block and <= 65536",
                self.max_quantum
            ));
        }
        if !(self.fade_ms.is_finite() && (0.0..=1000.0).contains(&self.fade_ms)) {
            return Err(format!("fade_ms {} must be in 0..=1000", self.fade_ms));
        }
        crate::lease::check_grace(self.idle_grace_s)?;
        self.personal()
            .validate()
            .map_err(|e| format!("[render] {e}"))?;
        if let Some(p) = self.room_params()? {
            // Rate-dependent bound (damping < fs/2.5) checked at the lowest common rate.
            p.validate(44100.0).map_err(|e| e.to_string())?;
        }
        if self.name.is_empty() || self.name.contains(char::is_whitespace) {
            return Err(format!(
                "node name '{}' must be non-empty, no spaces",
                self.name
            ));
        }
        Ok(())
    }

    /// Find the HRIR file (D-064). A bare path is tried as is; a relative one is tried
    /// against the config file's directory, then by file name in the data roots:
    /// `$HRTF_LINUX_DATA`, the repo layout next to the executable (`<exe>/../../data`),
    /// `<exe>/../share/hrtf-linux`, `/usr/local/share/hrtf-linux`, `/usr/share/hrtf-linux`
    /// (each `<root>/hrtf/<name>`; `$HRTF_LINUX_DATA` also `<root>/<name>`).
    /// Error = every place tried.
    pub fn resolve_hrir(&self) -> Result<PathBuf, String> {
        let data = std::env::var_os("HRTF_LINUX_DATA").filter(|d| !d.is_empty());
        let exe = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf));
        let raw = self.hrir_raw.as_deref().unwrap_or(&self.hrir);
        resolve_hrir(
            raw,
            self.base.as_deref(),
            data.as_deref().map(Path::new),
            exe.as_deref(),
        )
    }

    /// Effective room preset: explicit `[render] room`, else the `[headphone] type` class.
    pub fn room_preset(&self) -> RoomPreset {
        hrtf_core::room::effective_preset(self.room, self.headphone)
    }

    /// The four personalisation values (D-160..D-166) as one value for `hrtf_core`.
    pub fn personal(&self) -> hrtf_core::PersonalSettings {
        hrtf_core::PersonalSettings::from_pinna(&self.pinna, self.itd_scale)
    }

    /// Room parameters handed to the renderer (None = off). Overrides need a non-off preset.
    pub fn room_params(&self) -> Result<Option<RoomParams>, String> {
        let mut p = self.room_preset().params();
        match &mut p {
            None if !self.room_overrides.is_empty() => {
                return Err(
                    "[render] room_* keys need room = light|medium|custom (or a [headphone] type)"
                        .into(),
                )
            }
            None => {}
            Some(p) => {
                for (k, v) in &self.room_overrides {
                    p.set(k, *v)?;
                }
            }
        }
        Ok(p)
    }

    /// Fade length in samples at `rate` (at least 1).
    pub fn fade_samples(&self, rate: u32) -> u32 {
        ((self.fade_ms * 1e-3 * rate as f64).round() as u32).max(1)
    }

    /// Control socket path.
    pub fn socket_path(&self) -> PathBuf {
        if let Some(p) = &self.socket {
            return p.clone();
        }
        socket_dir().join(format!("{}.sock", self.name))
    }
}

/// Candidate locations for `raw`, in search order (see `NodeConfig::resolve_hrir`).
pub fn hrir_candidates(
    raw: &Path,
    base: Option<&Path>,
    data_env: Option<&Path>,
    exe_dir: Option<&Path>,
) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if raw.is_absolute() {
        v.push(raw.to_path_buf());
    } else {
        if let Some(b) = base {
            v.push(b.join(raw));
        }
        // relative to the working directory only for a path not coming from a config file
        if base.is_none() {
            v.push(raw.to_path_buf());
        }
    }
    if let Some(name) = raw.file_name() {
        if let Some(d) = data_env {
            v.push(d.join(name));
            v.push(d.join("hrtf").join(name));
        }
        if let Some(e) = exe_dir {
            v.push(e.join("../../data/hrtf").join(name));
            v.push(e.join("../share/hrtf-linux/hrtf").join(name));
        }
        v.push(Path::new("/usr/local/share/hrtf-linux/hrtf").join(name));
        v.push(Path::new("/usr/share/hrtf-linux/hrtf").join(name));
    }
    v
}

/// First existing candidate, else an error listing all of them.
pub fn resolve_hrir(
    raw: &Path,
    base: Option<&Path>,
    data_env: Option<&Path>,
    exe_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    let c = hrir_candidates(raw, base, data_env, exe_dir);
    if let Some(p) = c.iter().find(|p| p.is_file()) {
        return Ok(p.clone());
    }
    let tried: Vec<String> = c.iter().map(|p| format!("  {}", p.display())).collect();
    Err(format!(
        "HRIR file '{}' not found. Tried:\n{}\nSet [hrtf] sofa to an absolute path, put the file \
         next to the config, or set $HRTF_LINUX_DATA to a directory containing it (or hrtf/<name>)",
        raw.display(),
        tried.join("\n")
    ))
}

/// `$XDG_RUNTIME_DIR/hrtf-linux` (fallback `/tmp/hrtf-linux-<uid>`).
pub fn socket_dir() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(d) if !d.is_empty() => PathBuf::from(d).join("hrtf-linux"),
        _ => {
            // SAFETY: getuid has no preconditions.
            let uid = unsafe { libc_getuid() };
            PathBuf::from(format!("/tmp/hrtf-linux-{uid}"))
        }
    }
}

extern "C" {
    #[link_name = "getuid"]
    fn libc_getuid() -> u32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_template_parses() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/hrtf.toml");
        let c = NodeConfig::load(&p).unwrap();
        assert_eq!(c.name, "hrtf.sink");
        assert_eq!(c.description, "HRTF Spatial Audio");
        assert_eq!(c.layout, Layout::Stereo);
        assert_eq!(c.room_params().unwrap(), None, "room must default to off");
        assert!(
            c.personal().is_identity(),
            "personal knobs must default to 1.0"
        );
        // The commented personal keys in the template parse when uncommented.
        let text = std::fs::read_to_string(&p).unwrap();
        for k in hrtf_core::PersonalSettings::KEYS {
            let line = text
                .lines()
                .find(|l| l.starts_with(&format!("# {k} = ")))
                .unwrap_or_else(|| panic!("template documents {k}"));
            let c =
                NodeConfig::parse(&format!("[render]\n{}\n", &line[2..]), Path::new(".")).unwrap();
            assert!(c.personal().is_identity(), "{line}");
        }
        assert!(c.hrir.exists(), "{}", c.hrir.display());
        assert_eq!(
            c.resolve_hrir().unwrap().canonicalize().unwrap(),
            c.hrir.canonicalize().unwrap()
        );
    }

    #[test]
    fn hrir_resolution_order() {
        let td = std::env::temp_dir().join(format!("hrtf-res-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&td);
        let cfgdir = td.join("home/.config/hrtf-linux");
        let datadir = td.join("data");
        let repo_exe = td.join("repo/target/release");
        std::fs::create_dir_all(&cfgdir).unwrap();
        std::fs::create_dir_all(datadir.join("hrtf")).unwrap();
        std::fs::create_dir_all(&repo_exe).unwrap();
        std::fs::create_dir_all(td.join("repo/data/hrtf")).unwrap();
        let raw = Path::new("../data/hrtf/k.hrir");
        // nothing exists: error lists what was tried
        let e = resolve_hrir(raw, Some(&cfgdir), Some(&datadir), Some(&repo_exe)).unwrap_err();
        assert!(
            e.contains("Tried:") && e.contains("/usr/share/hrtf-linux/hrtf/k.hrir"),
            "{e}"
        );
        assert!(
            e.contains(&datadir.join("hrtf/k.hrir").display().to_string()),
            "{e}"
        );
        // exe-relative (repo build)
        std::fs::write(td.join("repo/data/hrtf/k.hrir"), b"x").unwrap();
        let p = resolve_hrir(raw, Some(&cfgdir), None, Some(&repo_exe)).unwrap();
        assert!(
            p.ends_with("target/release/../../data/hrtf/k.hrir"),
            "{}",
            p.display()
        );
        // $HRTF_LINUX_DATA beats the exe location
        std::fs::write(datadir.join("hrtf/k.hrir"), b"x").unwrap();
        let p = resolve_hrir(raw, Some(&cfgdir), Some(&datadir), Some(&repo_exe)).unwrap();
        assert_eq!(p, datadir.join("hrtf/k.hrir"));
        // relative to the config file beats both
        std::fs::create_dir_all(td.join("home/.config/data/hrtf")).unwrap();
        std::fs::write(td.join("home/.config/data/hrtf/k.hrir"), b"x").unwrap();
        let p = resolve_hrir(raw, Some(&cfgdir), Some(&datadir), Some(&repo_exe)).unwrap();
        assert_eq!(p, cfgdir.join("../data/hrtf/k.hrir"));
        // absolute path: used as is
        let abs = datadir.join("hrtf/k.hrir");
        assert_eq!(resolve_hrir(&abs, None, None, None).unwrap(), abs);
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn keys_and_errors() {
        let c = NodeConfig::parse(
            "[node]\nblock = 64\nlayout = \"7.1\"\ntarget = \"none\"\nbypass = true\n[render]\nupmix = false\nlf_crossover_hz = 0\n[routing]\nx = 1\n",
            Path::new("/base"),
        )
        .unwrap();
        assert_eq!(c.block, 64);
        assert_eq!(c.layout, Layout::Surround71);
        assert_eq!(c.target.as_deref(), Some("none"));
        assert!(c.bypass && !c.upmix);
        assert_eq!(c.lf_crossover_hz, 0.0);
        let c = NodeConfig::parse("[hrtf]\nsofa = \"x.hrir\"\n", Path::new("/base")).unwrap();
        assert_eq!(c.hrir, PathBuf::from("/base/x.hrir"));
        assert!(NodeConfig::parse("[node]\nblok = 64\n", Path::new(".")).is_err());
        assert!(NodeConfig::parse("[node]\nblock = 100\n", Path::new(".")).is_err());
        assert!(NodeConfig::parse("[node]\nlayout = \"quad\"\n", Path::new(".")).is_err());
        // auto = a 7.1 sink with content detection (D-250).
        let c = NodeConfig::parse("[node]\nlayout = \"auto\"\n", Path::new(".")).unwrap();
        assert!(c.auto_layout);
        assert_eq!(c.layout, Layout::Surround71);
        assert_eq!(c.layout_name(), "auto");
        let c = NodeConfig::parse("[node]\nlayout = \"5.1\"\n", Path::new(".")).unwrap();
        assert!(!c.auto_layout);
        assert_eq!(c.layout_name(), "5.1");
        assert!(NodeConfig::parse("[node]\nmax_quantum = 64\n", Path::new(".")).is_err());
        assert_eq!(NodeConfig::default().fade_samples(48000), 480);
        let c = NodeConfig::parse("[node]\nidle_grace_s = 8\n", Path::new(".")).unwrap();
        assert_eq!(c.idle_grace_s, 8.0);
        assert!(NodeConfig::parse("[node]\nidle_grace_s = 0\n", Path::new(".")).is_err());
    }

    /// `[render] pan_center` (D-240): default 0.5, range 0.25..=1.0, loud errors.
    #[test]
    fn pan_center_key() {
        let p = |t: &str| NodeConfig::parse(t, Path::new("/x"));
        assert_eq!(p("").unwrap().pan_center, 0.5);
        assert_eq!(
            p("").unwrap().pan_center,
            hrtf_core::UpmixParams::default().pan_center
        );
        for (s, v) in [("1", 1.0), ("1.0", 1.0), ("0.25", 0.25), ("0.7", 0.7)] {
            let c = p(&format!("[render]\npan_center = {s}\n")).unwrap();
            assert_eq!(c.pan_center, v);
        }
        for bad in ["0.2", "0", "-0.5", "1.01", "nan", "inf"] {
            let e = p(&format!("[render]\npan_center = {bad}\n")).unwrap_err();
            assert!(
                e.contains("pan_center") && e.contains("0.25..=1.0"),
                "{bad}: {e}"
            );
        }
        assert!(p("[render]\npan_center = \"wide\"\n").is_err());
    }

    /// `[render] upmix_synth` (D-140, D-200): default xfade, every value parses, unknown is a
    /// loud error.
    #[test]
    fn upmix_synth_key() {
        use hrtf_core::UpmixSynth;
        let p = |t: &str| NodeConfig::parse(t, Path::new("."));
        assert_eq!(p("").unwrap().upmix_synth, UpmixSynth::Xfade);
        for (s, m) in [
            ("bin", UpmixSynth::Bin),
            ("bank", UpmixSynth::Bank),
            ("xfade", UpmixSynth::Xfade),
        ] {
            let c = p(&format!("[render]\nupmix_synth = \"{s}\"\n")).unwrap();
            assert_eq!(c.upmix_synth, m);
            assert_eq!(c.upmix_synth.name(), s);
        }
        let e = p("[render]\nupmix_synth = \"fir\"\n").unwrap_err();
        assert!(e.contains("xfade|bin|bank"), "{e}");
        assert!(p("[render]\nupmix_synth = 1\n").is_err());
    }

    /// `[render] upmix_mode`: default auto, each value parses, unknown is a loud error.
    #[test]
    fn upmix_mode_key() {
        let p = |t: &str| NodeConfig::parse(t, Path::new("."));
        assert_eq!(p("").unwrap().upmix_mode, UpmixMode::Auto);
        for (s, m) in [
            ("auto", UpmixMode::Auto),
            ("relocate", UpmixMode::Relocate),
            ("passthrough", UpmixMode::Passthrough),
        ] {
            let c = p(&format!("[render]\nupmix_mode = \"{s}\"\n")).unwrap();
            assert_eq!(c.upmix_mode, m);
            assert_eq!(c.upmix_mode.name(), s);
        }
        let e = p("[render]\nupmix_mode = \"wide\"\n").unwrap_err();
        assert!(e.contains("auto|relocate|passthrough"), "{e}");
        assert!(p("[render]\nupmix_mode = 1\n").is_err());
    }

    /// `[render] pinna_strength` / `pinna_smooth_oct` (D-130): default identity; values
    /// parse; out-of-range and non-numbers are loud errors naming the allowed range.
    #[test]
    fn pinna_keys() {
        let p = |t: &str| NodeConfig::parse(t, Path::new("."));
        let c = p("").unwrap();
        assert_eq!(c.pinna, hrtf_core::PinnaParams::default());
        assert!(c.pinna.is_identity());
        let c = p("[render]\npinna_strength = 0.6\npinna_smooth_oct = 1\n").unwrap();
        assert_eq!((c.pinna.strength, c.pinna.smooth_oct), (0.6, 1.0));
        let c = p("[render]\npinna_strength = 0\n").unwrap();
        assert_eq!(c.pinna.strength, 0.0);
        for bad in ["1.5", "-0.1", "nan"] {
            let e = p(&format!("[render]\npinna_strength = {bad}\n")).unwrap_err();
            assert!(e.contains("0.0..=1.0"), "{bad}: {e}");
        }
        let e = p("[render]\npinna_smooth_oct = 5\n").unwrap_err();
        assert!(e.contains("0.1..=3"), "{e}");
        assert!(p("[render]\npinna_strength = \"low\"\n").is_err());
        assert!(p("[render]\npinna_strenght = 0.5\n").is_err());
    }

    /// `[render] itd_scale` / `pinna_freq_scale` (D-160, D-163): default identity; values
    /// parse; out-of-range and non-numbers are loud errors naming the range; the
    /// `PersonalSettings` TOML lines (what `hrtfctl fit` writes) parse back unchanged.
    #[test]
    fn personal_keys() {
        let p = |t: &str| NodeConfig::parse(t, Path::new("."));
        let c = p("").unwrap();
        assert_eq!(c.personal(), hrtf_core::PersonalSettings::default());
        assert!(c.personal().is_identity());
        let c = p("[render]
itd_scale = 1.15
pinna_freq_scale = 0.9
")
        .unwrap();
        assert_eq!((c.itd_scale, c.pinna.freq_scale), (1.15, 0.9));
        let c = p("[render]
itd_scale = 1
pinna_freq_scale = 1.25
")
        .unwrap();
        assert_eq!((c.itd_scale, c.pinna.freq_scale), (1.0, 1.25));
        for bad in ["1.31", "0.69", "nan", "-1"] {
            let e = p(&format!("[render]\nitd_scale = {bad}\n")).unwrap_err();
            assert!(
                e.contains("itd_scale") && e.contains("0.7..=1.3"),
                "{bad}: {e}"
            );
        }
        for bad in ["1.26", "0.79", "inf"] {
            let e = p(&format!("[render]\npinna_freq_scale = {bad}\n")).unwrap_err();
            assert!(
                e.contains("pinna_freq_scale") && e.contains("0.8..=1.25"),
                "{bad}: {e}"
            );
        }
        assert!(p("[render]\nitd_scale = \"big\"\n").is_err());
        assert!(p("[render]\nitd_scal = 1.1\n").is_err());
        let want = hrtf_core::PersonalSettings::new(0.6, 1.2, 0.85, 1.1).unwrap();
        let c = p(&format!("[render]\n{want}")).unwrap();
        assert_eq!(c.personal(), want);
    }

    /// Room model keys (D-110..D-112): default off; headphone class picks the preset when
    /// `room` is absent; explicit `room` wins; overrides need a non-off preset.
    #[test]
    fn room_and_headphone_keys() {
        let p = |t: &str| NodeConfig::parse(t, Path::new("."));
        let c = p("").unwrap();
        assert_eq!(c.room_params().unwrap(), None);
        let c = p("[headphone]\ntype = \"closed\"\n").unwrap();
        assert_eq!(c.room_preset(), RoomPreset::Medium);
        assert_eq!(c.room_params().unwrap(), Some(RoomParams::MEDIUM));
        let c = p("[headphone]\ntype = \"open\"\n").unwrap();
        assert_eq!(c.room_params().unwrap(), Some(RoomParams::LIGHT));
        let c = p("[render]\nroom = \"off\"\n[headphone]\ntype = \"closed\"\n").unwrap();
        assert_eq!(c.room_params().unwrap(), None);
        let c =
            p("[render]\nroom = \"custom\"\nroom_amount_db = -9\nroom_decay_ms = 250\n").unwrap();
        let rp = c.room_params().unwrap().unwrap();
        assert_eq!((rp.amount_db, rp.decay_ms), (-9.0, 250.0));
        assert!(p("[render]\nroom = \"big\"\n").is_err());
        assert!(p("[render]\nroom_amount_db = -9\n").is_err());
        assert!(p("[render]\nroom = \"light\"\nroom_amount_db = 6\n").is_err());
        assert!(p("[render]\nroom_bogus = 1\n").is_err());
        assert!(p("[headphone]\ntype = \"iem\"\n").is_err());
    }
}
