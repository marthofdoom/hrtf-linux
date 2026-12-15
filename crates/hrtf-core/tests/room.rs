//! Optional room model (D-102, D-110..): room OFF is bit-identical to the pre-room tree
//! (golden fingerprints); room ON is level-neutral (D-016), adds no latency, leaves the kept
//! (passthrough) path and the LF direct branch untouched.
mod common;
use common::*;
use hrtf_core::{Layout, RenderConfig, Renderer, UpmixMode};

fn fnv(acc: u64, x: &[f32]) -> u64 {
    x.iter().fold(acc, |h, v| {
        v.to_bits()
            .to_le_bytes()
            .iter()
            .fold(h, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3))
    })
}

/// Binaural 60 deg noise (raw KEMAR, keep-heavy in auto), then independent noise + click.
fn stereo_input() -> Vec<Vec<f32>> {
    let n = 64 * 256;
    let x = noise(n, 31, 0.3);
    let set = &kemar().set;
    let m = set.nearest(60.0, 0.0);
    let mut out: Vec<Vec<f32>> = (0..2)
        .map(|e| {
            let xd: Vec<f64> = x.iter().map(|v| *v as f64).collect();
            let y = hrtf_core::conv::convolve_f64(&xd, set.ir(m, e));
            let mut acc = vec![0.0f64; n];
            for (i, v) in y.iter().enumerate() {
                acc[i % n] += v;
            }
            acc.iter().map(|v| *v as f32).collect()
        })
        .collect();
    out[0].extend(noise(n, 32, 0.3));
    out[1].extend(noise(n, 33, 0.3));
    out[0][n + 5000] = 0.9;
    out
}

fn fingerprint(cfg: RenderConfig) -> u64 {
    let inputs = if cfg.layout == Layout::Stereo {
        stereo_input()
    } else {
        (0..cfg.layout.channels())
            .map(|c| noise(32 * 256, 50 + c as u64, 0.3))
            .collect()
    };
    let mut r = Renderer::new(kemar(), FS, cfg).unwrap();
    let (ol, or) = run(&mut r, &inputs);
    fnv(fnv(0xcbf2_9ce4_8422_2325, &ol), &or)
}

fn golden_cases() -> Vec<(&'static str, RenderConfig)> {
    let mut v = Vec::new();
    for b in [64usize, 128, 256] {
        for (name, mode) in [("auto", UpmixMode::Auto), ("relocate", UpmixMode::Relocate)] {
            let mut c = RenderConfig::new(Layout::Stereo, true, b);
            c.upmix_params.mode = mode;
            // The pre-room goldens are the per-bin synthesis (D-200: `xfade` is the default
            // now; its own goldens are `upmix_v2::xfade_golden_fingerprints`).
            c.upmix_params.synth = hrtf_core::UpmixSynth::Bin;
            // ... and the pre-D-240 pan law (`pan_center = 1`, bit-identical).
            c.upmix_params.pan_center = 1.0;
            v.push((name, c));
        }
    }
    v.push((
        "stereo-fixed",
        RenderConfig::new(Layout::Stereo, false, 128),
    ));
    v.push(("5.1", RenderConfig::new(Layout::Surround51, false, 128)));
    v
}

/// Room OFF (the default) reproduces the pre-room renderer bit for bit. Golden values were
/// produced by the tree BEFORE the room model existed (2026-11-03, development host; same
/// SIMD caveat as `upmix_v2::relocate_is_bit_identical_to_pre_v2`: regenerate from a
/// pre-room checkout on another CPU, never loosen to a tolerance).
#[test]
fn room_off_is_bit_identical_to_pre_room() {
    const GOLDEN: [u64; 8] = [
        0x0620_48bf_9d05_3dd2, // auto B=64
        0x7262_ab3c_0d3c_8e18, // relocate B=64 (= upmix_v2 pre-v2 golden)
        0x1112_f18e_6417_f9c2, // auto B=128
        0x2540_187c_6467_3ff8, // relocate B=128
        0x1b44_f873_b1c5_3f2a, // auto B=256
        0x002d_8890_973c_9061, // relocate B=256
        0x3ef7_32ab_f39a_b6eb, // stereo fixed (upmix off) B=128
        0xa8e2_0bbe_df23_617b, // 5.1 B=128
    ];
    for (i, (name, cfg)) in golden_cases().into_iter().enumerate() {
        let got = fingerprint(cfg);
        println!(
            "{name:12} B={:3}: {got:#018x} (pre-room {:#018x})",
            cfg.block, GOLDEN[i]
        );
        assert_eq!(got, GOLDEN[i], "{name} B={}", cfg.block);
    }
}

use hrtf_core::levels::{period_for, periodic_comb, power, render_steady, Shape, NOISE_RMS};
use hrtf_core::{RoomParams, RoomPreset};

fn with_room(mut c: RenderConfig, p: Option<RoomParams>) -> RenderConfig {
    c.room = p;
    c
}

fn presets() -> [(&'static str, RoomParams); 2] {
    [
        ("light", RoomPreset::Light.params().unwrap()),
        ("medium", RoomPreset::Medium.params().unwrap()),
    ]
}

/// Steady-state total two-ear power, dB re room off.
fn level_change(cfg: RenderConfig, p: RoomParams, inputs: &[Vec<f32>]) -> f64 {
    let pw = |c: RenderConfig| {
        let mut r = Renderer::new(kemar(), FS, c).unwrap();
        let (l, rr) = render_steady(&mut r, inputs);
        power(&l) + power(&rr)
    };
    10.0 * (pw(with_room(cfg, Some(p))) / pw(cfg)).log10()
}

/// D-016 / D-111: room ON is level-neutral vs OFF within 0.5 dB on decorrelated pink, for
/// every layout/mode; also printed (and bounded at 0.5 dB) for coherent pans.
#[test]
fn room_is_level_neutral() {
    let n = period_for(FS);
    let pink = |seed| periodic_comb(Shape::pink(), n, FS, seed, NOISE_RMS, (1, 0));
    let (p1, p2) = (pink(61), pink(62));
    let pan = |az: f64| {
        let phi = std::f64::consts::FRAC_PI_4 * (1.0 - az / 90.0);
        vec![
            p1.iter()
                .map(|v| v * phi.cos() as f32)
                .collect::<Vec<f32>>(),
            p1.iter().map(|v| v * phi.sin() as f32).collect(),
        ]
    };
    let mut cases: Vec<(String, RenderConfig, Vec<Vec<f32>>)> = Vec::new();
    for b in [64usize, 128] {
        for mode in [UpmixMode::Auto, UpmixMode::Relocate] {
            let mut c = RenderConfig::new(Layout::Stereo, true, b);
            c.upmix_params.mode = mode;
            cases.push((
                format!("B={b} {mode:?} decorr"),
                c,
                vec![p1.clone(), p2.clone()],
            ));
            for az in [0.0, 45.0, 90.0] {
                cases.push((format!("B={b} {mode:?} pan{az}"), c, pan(az)));
            }
        }
    }
    cases.push((
        "B=128 fixed decorr".into(),
        RenderConfig::new(Layout::Stereo, false, 128),
        vec![p1.clone(), p2.clone()],
    ));
    let six: Vec<Vec<f32>> = (0..6).map(|c| pink(70 + c)).collect();
    cases.push((
        "B=128 5.1 decorr".into(),
        RenderConfig::new(Layout::Surround51, false, 128),
        six,
    ));
    for (name, cfg, x) in &cases {
        let mut line = format!("{name:28}");
        for (pn, p) in presets() {
            let d = level_change(*cfg, p, x);
            line += &format!("  {pn} {d:+.3} dB");
            assert!(d.abs() <= 0.5, "{name} {pn}: {d:+.3} dB");
        }
        println!("{line}");
    }
}

/// Zero added latency: before the first reflection arrives (3 ms) the output with the room
/// on is exactly `g_d` x the room-off output; silence before a click stays silence.
#[test]
fn room_adds_no_latency() {
    for b in [64usize, 128] {
        let n = 64 * b;
        let t = 20 * b + 7;
        let mut x = vec![vec![0.0f32; n], vec![0.0f32; n]];
        x[0][t] = 0.9;
        x[1][t] = 0.4;
        let p = RoomPreset::Medium.params().unwrap();
        let mut c = RenderConfig::new(Layout::Stereo, true, b);
        c.upmix_params.mode = UpmixMode::Relocate;
        // No LF split: the whole output is the HRTF branch (the LF direct branch is not
        // scaled by g_d, D-110).
        c.lf_crossover_hz = 0.0;
        let mut off = Renderer::new(kemar(), FS, c).unwrap();
        let mut on = Renderer::new(kemar(), FS, with_room(c, Some(p))).unwrap();
        let g = 10f64.powf(on.info().room.as_ref().unwrap().direct_gain_db / 20.0) as f32;
        let (al, ar) = run(&mut off, &x);
        let (bl, br) = run(&mut on, &x);
        let pk = al.iter().chain(&ar).fold(0.0f32, |m, v| m.max(v.abs()));
        let first = (p.er_first_ms * 1e-3 * FS) as usize; // first reflection, samples
        let mut worst = 0.0f32;
        for i in 0..t + first {
            worst = worst
                .max((bl[i] - g * al[i]).abs())
                .max((br[i] - g * ar[i]).abs());
        }
        println!(
            "B={b}: max |on - g_d off| before first reflection = {:.2e} re peak",
            worst / pk
        );
        assert!(worst / pk < 1e-5);
        // Pre-click: no more than the room-off FFT round-off floor (no added pre-ringing).
        let pre = |x: &[f32], y: &[f32]| {
            x[..t]
                .iter()
                .chain(&y[..t])
                .fold(0.0f32, |m, v| m.max(v.abs()))
        };
        let (p_on, p_off) = (pre(&bl, &br), pre(&al, &ar));
        println!(
            "B={b}: pre-click max on {:.2e} / off {:.2e} re peak",
            p_on / pk,
            p_off / pk
        );
        assert!(p_on <= p_off + 1e-7 * pk);
    }
}

/// Kept (passthrough) content and the LF direct branch never get the room: passthrough
/// mode with the room on equals room off (to f32 rounding of the separate inverse FFT).
#[test]
fn room_skips_kept_content() {
    let x = stereo_input();
    for b in [64usize, 128] {
        let mut c = RenderConfig::new(Layout::Stereo, true, b);
        c.upmix_params.mode = UpmixMode::Passthrough;
        let mut off = Renderer::new(kemar(), FS, c).unwrap();
        let mut on = Renderer::new(kemar(), FS, with_room(c, RoomPreset::Medium.params())).unwrap();
        let (al, ar) = run(&mut off, &x);
        let (bl, br) = run(&mut on, &x);
        let pk = al.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        let d = al
            .iter()
            .zip(&bl)
            .chain(ar.iter().zip(&br))
            .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        println!(
            "B={b}: passthrough room on vs off max diff {:.2e} re peak",
            d / pk
        );
        assert!(d / pk < 1e-5);
    }
}

/// reset() clears the room state: a reset renderer repeats a fresh one bit for bit.
#[test]
fn room_reset_clears_state() {
    let x = stereo_input();
    let c = with_room(
        RenderConfig::new(Layout::Stereo, true, 128),
        RoomPreset::Light.params(),
    );
    let mut a = Renderer::new(kemar(), FS, c).unwrap();
    let first = run(&mut a, &x);
    a.reset();
    let again = run(&mut a, &x);
    assert!(first == again);
}

/// Rate independence (delays derived from ms) and parameter validation.
#[test]
fn room_params_validate_and_scale() {
    let p = RoomPreset::Medium.params().unwrap();
    for fs in [44100.0, 48000.0, 96000.0] {
        let r = hrtf_core::room::Room::new(fs, 128, p, Some(250.0)).unwrap();
        let i = r.info();
        let ms = i.max_delay as f64 / fs * 1e3;
        println!(
            "fs {fs}: taps/ear {}, max delay {ms:.2} ms, direct {:+.2} dB, early share {:.2}",
            i.taps_per_ear, i.direct_gain_db, i.early_share
        );
        assert!((ms - p.tail_ms).abs() < 2.0);
    }
    let mut bad = p;
    bad.amount_db = 3.0;
    assert!(hrtf_core::room::Room::new(48000.0, 128, bad, None).is_err());
}
