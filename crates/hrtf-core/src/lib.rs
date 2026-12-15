//! hrtf-core: the DSP. Everything here must be real-time safe:
//! no allocation, locks, syscalls or panics once `Renderer::process` is reachable.
//! All setup (HRIR load, resample, EQ design, calibration, FFT planning, buffers) happens
//! in constructors.

pub mod auto; // layout = "auto": 7.1 input, content-detected stereo upmix / 5.1 / 7.1 (D-250)
pub mod conv; // uniformly partitioned overlap-save FFT convolution (full-length HRIRs)
pub mod eq; // setup-time: solid-angle weights, diffuse-field EQ, pink-weighted power
pub mod itd; // setup-time ITD scaling (itd_scale, head size, D-160)
pub mod layout; // channel layouts, fixed speaker angles, plain-playback downmix
pub mod levels; // offline: test signals + plain-playback reference + level measurement
pub mod personal; // personalisation knobs for `hrtfctl fit` (D-160..D-166)
pub mod pinna; // setup-time pinna-detail scaling (pinna_strength D-130, pinna_freq_scale D-163)
pub mod render; // top-level Renderer: layout -> engine, LF split, DF EQ, LFE, faults
pub mod room; // optional early reflections + short tail on the HRTF branch (D-102, D-110)
pub mod rt; // real-time thread helpers (FTZ/DAZ)
pub mod sofa; // HRIR loading (.hrir converted from SOFA, D-005) + resample + lead trim
pub mod spatial; // stereo upmix: direction estimation + direct/ambient split + placement

pub use auto::{AutoParams, AutoRenderer, Detected};
pub use eq::{DiffuseCurve, EqParams, PinkMeter};
pub use itd::ItdReport;
pub use layout::Layout;
pub use personal::PersonalSettings;
pub use pinna::{PinnaParams, PinnaReport};
pub use render::{FaultSnapshot, Faults, RenderConfig, RenderInfo, Renderer, SourceInfo};
pub use room::{HeadphoneType, RoomParams, RoomPreset};
pub use sofa::{HrirSet, ResampleReport, TrimReport};
pub use spatial::{UpmixMode, UpmixParams, UpmixSynth};

/// Leading-delay trim threshold (D-020): dropped energy <= -60 dB of the measurement.
pub const TRIM_THRESH_DB: f64 = -60.0;
/// Samples kept before the earliest onset after the trim.
pub const TRIM_GUARD: usize = 4;

/// What setup did to the HRIR set, for logging and evidence.
#[derive(Debug, Clone, Copy)]
pub struct PrepareReport {
    pub resample: ResampleReport,
    pub trim: TrimReport,
    /// Diffuse-field EQ FIR length at the graph rate, and energy dropped by its cut (dB).
    pub eq_len: usize,
    pub eq_tail_db: f64,
    /// Pinna-detail scaling (identity = skipped, the default).
    pub pinna: PinnaReport,
    /// ITD scaling (identity = skipped, the default).
    pub itd: ItdReport,
}

/// Everything the renderer needs, at one graph rate.
#[derive(Debug, Clone)]
pub struct Hrtf {
    /// HRIRs at the graph rate with the common lead trimmed. NOT equalised: the
    /// diffuse-field EQ is the separate `eq_fir` (applied once per ear, `crate::eq`).
    pub set: HrirSet,
    /// Rate-independent DF / EQ curve measured on the native-rate set.
    pub curve: DiffuseCurve,
    /// Minimum-phase DF EQ FIR at the graph rate.
    pub eq_fir: Vec<f64>,
    pub report: PrepareReport,
}

impl Hrtf {
    /// Setup pipeline: DF curve from the native set -> resample once to the graph rate
    /// -> trim the common lead -> EQ FIR at the graph rate. Level calibration is per
    /// layout, in `Renderer::new` (D-018); no global normalisation (D-012 superseded).
    pub fn from_raw(
        raw: &HrirSet,
        sample_rate: f64,
        eq: &EqParams,
    ) -> Result<Self, sofa::SofaError> {
        Self::from_raw_with(raw, sample_rate, eq, &PinnaParams::default())
    }

    /// As [`Hrtf::from_raw`] with pinna-detail scaling (D-130). The transform runs on the
    /// NATIVE-rate set first, so the DF curve (measured on the native set), the EQ FIR
    /// and the per-layout calibration (`Renderer::new`) all follow the transformed set:
    /// it stays diffuse-flat and level-neutral (D-016). `strength == 1` skips it: the
    /// result is bit-identical to `from_raw`.
    pub fn from_raw_with(
        raw: &HrirSet,
        sample_rate: f64,
        eq: &EqParams,
        pinna: &PinnaParams,
    ) -> Result<Self, sofa::SofaError> {
        Self::from_raw_personal(
            raw,
            sample_rate,
            eq,
            &PersonalSettings::from_pinna(pinna, 1.0),
        )
    }

    /// As [`Hrtf::from_raw`] with all personalisation knobs (D-160..D-166): pinna detail
    /// (frequency scale, then strength), then ITD scale, all on the NATIVE-rate set before
    /// the DF curve, so EQ and calibration follow (D-016). Identity knobs are skipped
    /// (bit-identical to `from_raw`).
    pub fn from_raw_personal(
        raw: &HrirSet,
        sample_rate: f64,
        eq: &EqParams,
        personal: &PersonalSettings,
    ) -> Result<Self, sofa::SofaError> {
        personal.validate().map_err(sofa::SofaError::Processing)?;
        let pinna = personal.pinna();
        let scaled;
        let (raw, pinna) = if pinna.is_identity() {
            (raw, PinnaReport::identity(pinna, raw.ir_len()))
        } else {
            let (s, rep) = pinna::scale_pinna(raw, &pinna)?;
            scaled = s;
            (&scaled, rep)
        };
        let shifted;
        let (raw, itd) = if personal.itd_scale == 1.0 {
            (raw, ItdReport::identity(raw.ir_len()))
        } else {
            let (s, rep) = itd::scale_itd(raw, personal.itd_scale)?;
            shifted = s;
            (&shifted, rep)
        };
        let curve = DiffuseCurve::from_set(raw, eq)?;
        let (mut set, resample) = raw.resampled(sample_rate)?;
        let trim = set.trim_common_lead(TRIM_THRESH_DB, TRIM_GUARD);
        let (eq_fir, eq_tail_db) = curve.min_phase_fir(sample_rate)?;
        Ok(Hrtf {
            report: PrepareReport {
                resample,
                trim,
                eq_len: eq_fir.len(),
                eq_tail_db,
                pinna,
                itd,
            },
            set,
            curve,
            eq_fir,
        })
    }

    pub fn sample_rate(&self) -> f64 {
        self.set.sample_rate()
    }

    /// Full-length equalised IR of measurement `m`, `ear` (HRIR * EQ, f64): what the
    /// renderer's HRTF path applies (before the per-source calibration gain). Tests and
    /// null tests compare against this.
    pub fn composite_ir(&self, m: usize, ear: usize) -> Vec<f64> {
        conv::convolve_f64(self.set.ir(m, ear), &self.eq_fir)
    }

    /// Pink-weighted (20 Hz-20 kHz) power meter including the DF EQ, for calibration.
    pub fn pink_meter(&self) -> Result<PinkMeter, sofa::SofaError> {
        PinkMeter::new(
            self.sample_rate(),
            self.set.ir_len(),
            levels::BAND_LO_HZ,
            levels::BAND_HI_HZ,
            Some(&self.curve),
        )
    }
}

/// Load a `.hrir` file and prepare it for `sample_rate` with default EQ parameters.
pub fn prepare(path: &std::path::Path, sample_rate: f64) -> Result<Hrtf, sofa::SofaError> {
    let raw = HrirSet::load(path)?;
    Hrtf::from_raw(&raw, sample_rate, &EqParams::default())
}

/// [`prepare`] with pinna-detail scaling (`pinna_strength`, D-130).
pub fn prepare_with(
    path: &std::path::Path,
    sample_rate: f64,
    pinna: &PinnaParams,
) -> Result<Hrtf, sofa::SofaError> {
    let raw = HrirSet::load(path)?;
    Hrtf::from_raw_with(&raw, sample_rate, &EqParams::default(), pinna)
}

/// [`prepare`] with all personalisation knobs (D-160..D-166).
pub fn prepare_personal(
    path: &std::path::Path,
    sample_rate: f64,
    personal: &PersonalSettings,
) -> Result<Hrtf, sofa::SofaError> {
    let raw = HrirSet::load(path)?;
    personal.build(&raw, sample_rate)
}

/// Workspace-relative default HRIR path resolved from this crate's manifest dir
/// (used by tests and the CLI default).
pub fn default_hrir_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(sofa::DEFAULT_HRIR)
}
