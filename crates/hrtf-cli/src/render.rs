//! `hrtfctl render`: WAV in -> binaural f32 stereo WAV out.

use crate::args::{db, Args};
use crate::CliError;
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use hrtf_core::{prepare_personal, AutoParams, AutoRenderer, Layout, RenderConfig, Renderer};

/// Read the whole WAV as per-channel f32 vectors plus the sample rate.
fn read_wav(path: &str) -> Result<(Vec<Vec<f32>>, u32), String> {
    let mut rd = WavReader::open(path).map_err(|e| format!("{path}: {e}"))?;
    let spec = rd.spec();
    let ch = spec.channels as usize;
    let mut chans: Vec<Vec<f32>> = vec![Vec::new(); ch];
    match (spec.sample_format, spec.bits_per_sample) {
        (SampleFormat::Float, 32) => {
            for (i, s) in rd.samples::<f32>().enumerate() {
                chans[i % ch].push(s.map_err(|e| format!("{path}: {e}"))?);
            }
        }
        (SampleFormat::Int, bits @ (16 | 24)) => {
            let scale = 1.0 / (1u64 << (bits - 1)) as f32;
            for (i, s) in rd.samples::<i32>().enumerate() {
                chans[i % ch].push(s.map_err(|e| format!("{path}: {e}"))? as f32 * scale);
            }
        }
        (f, b) => {
            return Err(format!(
                "{path}: unsupported WAV format {f:?} {b}-bit (need 32-bit float, 16-bit or 24-bit PCM)"
            ))
        }
    }
    Ok((chans, spec.sample_rate))
}

/// One status line for the pinna-detail scaling (D-130, D-163).
pub fn pinna_line(p: &hrtf_core::PinnaReport) -> String {
    if p.applied {
        format!(
            "pinna:       strength {} (smooth {} oct), freq scale {}, len {} -> {}, tail cut {:.1} dB, {:.0} ms",
            p.params.strength,
            p.params.smooth_oct,
            p.params.freq_scale,
            p.from_len,
            p.to_len,
            p.worst_tail_db,
            p.ms
        )
    } else {
        "pinna:       strength 1, freq scale 1 (measured HRTF, transform off)".to_string()
    }
}

/// One status line for the ITD scaling (D-160).
pub fn itd_line(r: &hrtf_core::ItdReport) -> String {
    if r.applied {
        format!(
            "itd:         scale {} (max ITD {:.0} us, far-ear shift up to {:+.2} samples), len {} -> {}, head drop {:.1} dB, tail cut {:.1} dB, {:.0} ms",
            r.scale, r.max_itd_us, r.max_shift, r.from_len, r.to_len, r.worst_head_db, r.worst_tail_db, r.ms
        )
    } else {
        "itd:         scale 1 (measured HRTF, transform off)".to_string()
    }
}

/// `--upmix-synth bin|bank|xfade` (D-140, D-200; default xfade, bin = the pre-D-200 per-bin
/// synthesis).
pub(crate) fn upmix_synth_arg(a: &Args) -> Result<hrtf_core::UpmixSynth, CliError> {
    match a.get("upmix-synth") {
        None => Ok(hrtf_core::UpmixSynth::default()),
        Some(s) => hrtf_core::UpmixSynth::parse(s).ok_or_else(|| {
            CliError::Usage(format!("--upmix-synth must be bin|bank|xfade, got '{s}'"))
        }),
    }
}

/// `--pan-center C` (D-240): centre slope of the pan image law, 0.25..=1 (default 0.5; 1 = the
/// pre-D-240 law).
pub(crate) fn pan_center_arg(a: &Args) -> Result<f64, CliError> {
    match a.num::<f64>("pan-center")? {
        None => Ok(hrtf_core::UpmixParams::default().pan_center),
        Some(c) if (0.25..=1.0).contains(&c) => Ok(c),
        Some(c) => Err(CliError::Usage(format!(
            "--pan-center must be in 0.25..=1, got {c}"
        ))),
    }
}

enum Core {
    Fixed(Box<Renderer>),
    Auto(Box<AutoRenderer>),
}

pub fn run(argv: &[String]) -> Result<bool, CliError> {
    let a = Args::parse(
        argv,
        &[
            "layout",
            "upmix",
            "upmix-mode",
            "upmix-synth",
            "pan-center",
            "block",
            "hrir",
            "lfe-gain-db",
            "lf-crossover-hz",
            "room",
            "headphone",
            "room-param",
            "pinna-strength",
            "pinna-smooth-oct",
            "pinna-freq-scale",
            "itd-scale",
        ],
    )?;
    let [inp, outp] = a.positional.as_slice() else {
        return Err(CliError::Usage("render needs in.wav and out.wav".into()));
    };
    // `auto` (D-250): the node's 7.1 sink with content detection. The file may have 2
    // (FL FR), 6 (FL FR FC LFE RL RR, as PipeWire maps a 5.1 stream) or 8 channels.
    let auto = a.get("layout") == Some("auto");
    let layout = match a.get("layout") {
        Some("auto") => Layout::Surround71,
        Some(s) => {
            Layout::parse(s).ok_or_else(|| CliError::Usage(format!("unknown layout '{s}'")))?
        }
        None => return Err(CliError::Usage("render needs --layout".into())),
    };
    let upmix = match a.get("upmix") {
        None | Some("on") => true,
        Some("off") => false,
        Some(s) => {
            return Err(CliError::Usage(format!(
                "--upmix must be on|off, got '{s}'"
            )))
        }
    };
    let mode = match a.get("upmix-mode") {
        None => hrtf_core::UpmixMode::default(),
        Some(s) => hrtf_core::UpmixMode::parse(s).ok_or_else(|| {
            CliError::Usage(format!(
                "--upmix-mode must be auto|relocate|passthrough, got '{s}'"
            ))
        })?,
    };
    let synth = upmix_synth_arg(&a)?;
    let pan_center = pan_center_arg(&a)?;
    let block = a.block()?.unwrap_or(128);
    let lfe_db = a.num::<f64>("lfe-gain-db")?.unwrap_or(-6.0);
    let xo = a.num::<f64>("lf-crossover-hz")?;
    let hrir_path = a.hrir_path();
    let (room_preset, room) = room_from_args(&a)?;
    let personal = a.personal()?;

    let (mut chans, rate) = read_wav(inp)?;
    if auto {
        if !matches!(chans.len(), 2 | 6 | 8) {
            return Err(format!(
                "{inp} has {} channels; --layout auto takes 2, 6 or 8",
                chans.len()
            )
            .into());
        }
        let n = chans[0].len();
        chans.resize(8, vec![0.0; n]);
    }
    if chans.len() != layout.channels() {
        return Err(format!(
            "{inp} has {} channels but layout {} needs {}",
            chans.len(),
            layout.name(),
            layout.channels()
        )
        .into());
    }
    let n_in = chans[0].len();

    let hrtf = prepare_personal(&hrir_path, rate as f64, &personal)
        .map_err(|e| format!("{}: {e}", hrir_path.display()))?;
    let set = &hrtf.set;
    let mut cfg = RenderConfig::new(layout, upmix, block);
    cfg.lfe_gain_db = lfe_db;
    cfg.upmix_params.mode = mode;
    cfg.upmix_params.synth = synth;
    cfg.upmix_params.pan_center = pan_center;
    if let Some(x) = xo {
        cfg.lf_crossover_hz = x;
    }
    cfg.room = room;
    let mut r = if auto {
        Core::Auto(Box::new(
            AutoRenderer::new(&hrtf, rate as f64, cfg, AutoParams::default())
                .map_err(|e| e.to_string())?,
        ))
    } else {
        Core::Fixed(Box::new(
            Renderer::new(&hrtf, rate as f64, cfg).map_err(|e| e.to_string())?,
        ))
    };
    // Detected mode per block start (auto only): (sample, mode).
    let mut timeline: Vec<(usize, hrtf_core::Detected)> = Vec::new();
    let _fp = hrtf_core::rt::enable_ftz_daz();

    // Full tail: n_in + HRIR + EQ length - 2 frames, nothing cut.
    let n_out = n_in + set.ir_len() + hrtf.eq_fir.len() - 2;
    let nblocks = n_out.div_ceil(block);
    let mut out_l = vec![0.0f32; nblocks * block];
    let mut out_r = vec![0.0f32; nblocks * block];
    let mut inbuf: Vec<Vec<f32>> = vec![vec![0.0f32; block]; chans.len()];
    for k in 0..nblocks {
        let lo = k * block;
        for (buf, src) in inbuf.iter_mut().zip(&chans) {
            buf.fill(0.0);
            if lo < n_in {
                let hi = (lo + block).min(n_in);
                buf[..hi - lo].copy_from_slice(&src[lo..hi]);
            }
        }
        let refs: Vec<&[f32]> = inbuf.iter().map(|v| v.as_slice()).collect();
        match &mut r {
            Core::Fixed(r) => r.process(
                &refs,
                &mut out_l[lo..lo + block],
                &mut out_r[lo..lo + block],
            ),
            Core::Auto(r) => {
                r.process(
                    &refs,
                    &mut out_l[lo..lo + block],
                    &mut out_r[lo..lo + block],
                );
                let d = r.detected();
                if timeline.last().map(|t| t.1) != Some(d) {
                    timeline.push((lo, d));
                }
            }
        }
    }
    out_l.truncate(n_out);
    out_r.truncate(n_out);

    let peak = out_l
        .iter()
        .chain(&out_r)
        .fold(0.0f32, |m, v| m.max(v.abs())) as f64;

    let rep = &hrtf.report;
    eprintln!("hrir:        {}", set.name);
    eprintln!(
        "resample:    {} -> {} Hz, len {} -> {}, worst spill {:.1} dB",
        rep.resample.from_rate,
        rep.resample.to_rate,
        rep.resample.from_len,
        rep.resample.to_len,
        rep.resample.worst_spill_db
    );
    eprintln!(
        "lead trim:   {} samples ({:.3} ms), dropped <= {:.1} dB re louder ear",
        rep.trim.dropped, rep.trim.ms, rep.trim.worst_pair_db
    );
    eprintln!(
        "DF EQ:       {} taps, tail cut {:.1} dB",
        rep.eq_len, rep.eq_tail_db
    );
    eprintln!("{}", pinna_line(&rep.pinna));
    eprintln!("{}", itd_line(&rep.itd));
    let (sources, stereo_info) = match &r {
        Core::Fixed(r) => (&r.info().sources, r.info()),
        Core::Auto(r) => (&r.info().sources, &r.info().stereo),
    };
    for si in sources.iter().filter(|s| !s.label.starts_with("grid")) {
        eprintln!(
            "cal gain:    {}: {:+.2} dB",
            si.label,
            20.0 * si.gain.log10()
        );
    }
    if let Some(d) = stereo_info.lf_delay {
        eprintln!(
            "LF split:    LR4 {} Hz, direct delay {d} samples",
            cfg.lf_crossover_hz
        );
    }
    if auto {
        eprintln!("layout:      auto (7.1 input, content detected; D-250)");
        for (i, (at, d)) in timeline.iter().enumerate() {
            eprintln!(
                "detected:    {:9.3} s  {}{}",
                *at as f64 / rate as f64,
                d.name(),
                if i == 0 { " (start)" } else { "" }
            );
        }
        eprintln!(
            "transitions: {}",
            match &r {
                Core::Auto(r) => r.transitions(),
                Core::Fixed(_) => 0,
            }
        );
    } else {
        eprintln!("layout:      {}", layout.name());
    }
    if upmix {
        eprintln!(
            "upmix:       on, mode {}, synth {}",
            mode.name(),
            synth.name()
        );
    } else {
        eprintln!("upmix:       off");
    }
    match &stereo_info.room {
        None => eprintln!("room:        off"),
        Some(ri) => eprintln!(
            "room:        {} (amount {:+.1} dB re direct, decay {} ms, {} taps/ear, direct {:+.2} dB)",
            room_preset.name(),
            ri.params.amount_db,
            ri.params.decay_ms,
            ri.taps_per_ear,
            ri.direct_gain_db
        ),
    }
    eprintln!("block:       {block}");
    eprintln!("frames:      in {n_in}, out {n_out}");
    eprintln!("output peak: {:.1} dBFS", db(peak));
    if peak > 1.0 {
        eprintln!(
            "NOTE: output peak +{:.1} dBFS exceeds full scale (f32 file keeps it). No limiter by design (D-016): the level matches plain playback, so the input itself is that hot.",
            db(peak)
        );
    }
    let fault = match &r {
        Core::Fixed(r) => r.fault(),
        Core::Auto(r) => r.fault(),
    };
    if fault {
        return Err(
            "renderer reported a fault (output is not trustworthy); not writing file"
                .to_string()
                .into(),
        );
    }

    let spec = WavSpec {
        channels: 2,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: SampleFormat::Float,
    };
    let mut w = WavWriter::create(outp, spec).map_err(|e| format!("{outp}: {e}"))?;
    for (l, rr) in out_l.iter().zip(&out_r) {
        w.write_sample(*l).map_err(|e| format!("{outp}: {e}"))?;
        w.write_sample(*rr).map_err(|e| format!("{outp}: {e}"))?;
    }
    w.finalize().map_err(|e| format!("{outp}: {e}"))?;
    Ok(true)
}

/// `--room off|light|medium|custom`, `--headphone none|open|closed` (picks the preset when
/// `--room` is absent, D-112), `--room-param k=v[,k=v...]` (overrides on any non-off preset).
pub fn room_from_args(
    a: &Args,
) -> Result<(hrtf_core::RoomPreset, Option<hrtf_core::RoomParams>), CliError> {
    use hrtf_core::{HeadphoneType, RoomPreset};
    let room = match a.get("room") {
        None => None,
        Some(s) => Some(RoomPreset::parse(s).ok_or_else(|| {
            CliError::Usage(format!("--room must be off|light|medium|custom, got '{s}'"))
        })?),
    };
    let hp = match a.get("headphone") {
        None => HeadphoneType::None,
        Some(s) => HeadphoneType::parse(s).ok_or_else(|| {
            CliError::Usage(format!("--headphone must be none|open|closed, got '{s}'"))
        })?,
    };
    let preset = hrtf_core::room::effective_preset(room, hp);
    let mut params = preset.params();
    if let Some(list) = a.get("room-param") {
        let p = params.as_mut().ok_or_else(|| {
            CliError::Usage("--room-param needs a room preset (--room light|medium|custom)".into())
        })?;
        for kv in list.split(',') {
            let (k, v) = kv
                .split_once('=')
                .ok_or_else(|| CliError::Usage(format!("--room-param '{kv}': need key=value")))?;
            let v: f64 = v
                .trim()
                .parse()
                .map_err(|_| CliError::Usage(format!("--room-param '{kv}': bad number")))?;
            p.set(k.trim(), v).map_err(CliError::Usage)?;
        }
    }
    Ok((preset, params))
}
