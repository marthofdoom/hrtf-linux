//! Setup-time personalisation knobs (`hrtfctl fit`, DESIGN-personalise, D-100/D-101,
//! D-160..D-166): one value type for the calibration tool and the config, and one call
//! that builds a prepared [`Hrtf`] from a loaded set.
//!
//! Order of the transforms (all on the NATIVE-rate set, before the DF curve, resample,
//! lead trim, EQ and the per-layout calibration, so the result stays diffuse-flat and
//! level-neutral, D-016): pinna detail (frequency scale, then strength; `crate::pinna`),
//! then ITD scale (`crate::itd`, measured on the pinna output). All defaults = identity:
//! nothing is computed and the prepared set is bit-identical to `prepare`.

use crate::eq::EqParams;
use crate::pinna::{PinnaParams, DEFAULT_SMOOTH_OCT};
use crate::sofa::{HrirSet, SofaError};
use crate::Hrtf;

/// The four personalisation values. `Default` = measured HRTF (identity).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PersonalSettings {
    /// Pinna-detail strength, 0..=1 (D-130). 1 = measured.
    pub pinna_strength: f64,
    /// Envelope smoothing width, octaves, 0.1..=3 (D-131). 1.5 default.
    pub pinna_smooth_oct: f64,
    /// ITD scale (head size), 0.7..=1.3. 1 = measured, > 1 = larger head.
    pub itd_scale: f64,
    /// Pinna-detail frequency scale (pinna size), 0.8..=1.25. 1 = measured, > 1 = smaller
    /// pinna (notches/peaks move up by this factor).
    pub pinna_freq_scale: f64,
}

impl Default for PersonalSettings {
    fn default() -> Self {
        PersonalSettings {
            pinna_strength: 1.0,
            pinna_smooth_oct: DEFAULT_SMOOTH_OCT,
            itd_scale: 1.0,
            pinna_freq_scale: 1.0,
        }
    }
}

impl PersonalSettings {
    /// Config keys (`[render]` section of hrtf.toml), in `Display` order.
    pub const KEYS: [&'static str; 4] = [
        "pinna_strength",
        "pinna_smooth_oct",
        "itd_scale",
        "pinna_freq_scale",
    ];

    /// Validating constructor: every value range-checked, the error names the range.
    pub fn new(
        pinna_strength: f64,
        pinna_smooth_oct: f64,
        itd_scale: f64,
        pinna_freq_scale: f64,
    ) -> Result<Self, String> {
        let p = PersonalSettings {
            pinna_strength,
            pinna_smooth_oct,
            itd_scale,
            pinna_freq_scale,
        };
        p.validate()?;
        Ok(p)
    }

    /// Loud range check of all four values.
    pub fn validate(&self) -> Result<(), String> {
        self.pinna().validate()?;
        crate::itd::validate_scale(self.itd_scale)
    }

    /// Set one value by its config key (no range check: call [`Self::validate`] after).
    /// Unknown key -> Err.
    pub fn set(&mut self, key: &str, v: f64) -> Result<(), String> {
        match key {
            "pinna_strength" => self.pinna_strength = v,
            "pinna_smooth_oct" => self.pinna_smooth_oct = v,
            "itd_scale" => self.itd_scale = v,
            "pinna_freq_scale" => self.pinna_freq_scale = v,
            _ => return Err(format!("unknown personal key '{key}'")),
        }
        Ok(())
    }

    /// Value by config key.
    pub fn get(&self, key: &str) -> Option<f64> {
        Some(match key {
            "pinna_strength" => self.pinna_strength,
            "pinna_smooth_oct" => self.pinna_smooth_oct,
            "itd_scale" => self.itd_scale,
            "pinna_freq_scale" => self.pinna_freq_scale,
            _ => return None,
        })
    }

    /// All transforms skipped (bit-identical to the measured set).
    pub fn is_identity(&self) -> bool {
        self.pinna().is_identity() && self.itd_scale == 1.0
    }

    /// The pinna-transform part.
    pub fn pinna(&self) -> PinnaParams {
        PinnaParams {
            strength: self.pinna_strength,
            smooth_oct: self.pinna_smooth_oct,
            freq_scale: self.pinna_freq_scale,
        }
    }

    /// From the pinna part plus an ITD scale.
    pub fn from_pinna(p: &PinnaParams, itd_scale: f64) -> Self {
        PersonalSettings {
            pinna_strength: p.strength,
            pinna_smooth_oct: p.smooth_oct,
            itd_scale,
            pinna_freq_scale: p.freq_scale,
        }
    }

    /// THE call for the fit tool: build a prepared HRTF at `sample_rate` from an already
    /// loaded native set (load it once with [`HrirSet::load`]; reuse it per trial).
    /// Default EQ parameters. Cost (release, KEMAR 710 x 2 x 512 at 44.1 -> 48 kHz, see
    /// evidence/personal-knobs-progress.md): identity ~= `prepare`; all knobs active
    /// stays within the 0.5 s budget. Then build a `Renderer` per layout as usual.
    pub fn build(&self, raw: &HrirSet, sample_rate: f64) -> Result<Hrtf, SofaError> {
        Hrtf::from_raw_personal(raw, sample_rate, &EqParams::default(), self)
    }
}

/// `key = value` lines (TOML, the `[render]` keys), one per value, `Debug` float format
/// (always a float literal, shortest round-trip: parses back to the same f64). Only valid
/// settings are printed: otherwise a single comment line `# invalid: <reason>` (so NaN,
/// inf or out-of-range values can never reach a config file as keys).
impl std::fmt::Display for PersonalSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Err(e) = self.validate() {
            return writeln!(f, "# invalid: {}", e.replace('\n', " "));
        }
        for k in Self::KEYS {
            // KEYS are all known to get().
            writeln!(f, "{k} = {:?}", self.get(k).unwrap_or(f64::NAN))?;
        }
        Ok(())
    }
}
