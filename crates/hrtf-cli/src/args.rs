//! Minimal flag parser: `--name value` pairs plus positionals.

use crate::CliError;
use std::collections::HashMap;

pub struct Args {
    flags: HashMap<String, String>,
    pub positional: Vec<String>,
}

impl Args {
    /// Parse `argv`, accepting only the flag names in `allowed` (without dashes).
    /// Every flag takes exactly one value.
    pub fn parse(argv: &[String], allowed: &[&str]) -> Result<Args, CliError> {
        let mut flags = HashMap::new();
        let mut positional = Vec::new();
        let mut it = argv.iter();
        while let Some(a) = it.next() {
            if let Some(name) = a.strip_prefix("--") {
                if !allowed.contains(&name) {
                    return Err(CliError::Usage(format!("unknown option '{a}'")));
                }
                let v = it
                    .next()
                    .ok_or_else(|| CliError::Usage(format!("option '{a}' needs a value")))?;
                if flags.insert(name.to_string(), v.clone()).is_some() {
                    return Err(CliError::Usage(format!("option '{a}' given twice")));
                }
            } else {
                positional.push(a.clone());
            }
        }
        Ok(Args { flags, positional })
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.flags.get(name).map(String::as_str)
    }

    /// Parse a numeric flag, `None` if absent.
    pub fn num<T: std::str::FromStr>(&self, name: &str) -> Result<Option<T>, CliError> {
        match self.get(name) {
            None => Ok(None),
            Some(s) => s
                .parse::<T>()
                .map(Some)
                .map_err(|_| CliError::Usage(format!("bad value '{s}' for --{name}"))),
        }
    }

    /// Block size: must be a power of two >= 16 (matches the core's requirement).
    pub fn block(&self) -> Result<Option<usize>, CliError> {
        let b = self.num::<usize>("block")?;
        if let Some(b) = b {
            if b < 16 || !b.is_power_of_two() {
                return Err(CliError::Usage(format!(
                    "--block {b} must be a power of two >= 16"
                )));
            }
        }
        Ok(b)
    }

    /// Positive finite seconds.
    pub fn seconds(&self) -> Result<Option<f64>, CliError> {
        let s = self.num::<f64>("seconds")?;
        if let Some(s) = s {
            if !(s.is_finite() && s > 0.0) {
                return Err(CliError::Usage(format!("--seconds {s} must be > 0")));
            }
        }
        Ok(s)
    }

    /// `--pinna-strength S [--pinna-smooth-oct O]` (D-130); defaults = identity.
    /// Out-of-range values are a usage error naming the allowed range.
    pub fn pinna(&self) -> Result<hrtf_core::PinnaParams, CliError> {
        let mut p = hrtf_core::PinnaParams::default();
        if let Some(s) = self.num::<f64>("pinna-strength")? {
            p.strength = s;
        }
        if let Some(o) = self.num::<f64>("pinna-smooth-oct")? {
            p.smooth_oct = o;
        }
        if let Some(f) = self.num::<f64>("pinna-freq-scale")? {
            p.freq_scale = f;
        }
        p.validate().map_err(CliError::Usage)?;
        Ok(p)
    }

    /// All personalisation flags (D-160..D-166): `--pinna-strength S --pinna-smooth-oct O
    /// --pinna-freq-scale F --itd-scale S`; defaults = identity. Range errors are usage
    /// errors naming the allowed range.
    pub fn personal(&self) -> Result<hrtf_core::PersonalSettings, CliError> {
        let p = self.pinna()?;
        let itd = self.num::<f64>("itd-scale")?.unwrap_or(1.0);
        let s = hrtf_core::PersonalSettings::from_pinna(&p, itd);
        s.validate().map_err(CliError::Usage)?;
        Ok(s)
    }

    /// Flag names accepted by [`Args::personal`].
    pub const PERSONAL_FLAGS: [&'static str; 4] = [
        "pinna-strength",
        "pinna-smooth-oct",
        "pinna-freq-scale",
        "itd-scale",
    ];

    pub fn hrir_path(&self) -> std::path::PathBuf {
        match self.get("hrir") {
            Some(p) => p.into(),
            None => hrtf_core::default_hrir_path(),
        }
    }
}

/// Amplitude to dB (floor at -400 so zero residuals print finitely).
pub fn db(x: f64) -> f64 {
    if x <= 0.0 {
        -400.0
    } else {
        (20.0 * x.log10()).max(-400.0)
    }
}
