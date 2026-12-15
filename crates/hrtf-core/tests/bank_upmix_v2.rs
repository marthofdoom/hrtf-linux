//! D-140 COPY: `upmix_v2.rs` with every RenderConfig built by `bank_cfg` / `bank_nosplit`
//! (`upmix_synth = bank`); same gates as the original. Do not edit by hand: regenerate.
#![allow(unused_imports)]
//! Upmix v2 Stage 1 (D-028, D-035): classify + passthrough.
//! * binaural (ITD/ILD-bearing) stereo passes through: location cues unchanged;
//! * coincident amplitude pans are still relocated, bit-identical to `Relocate`;
//! * (bank copy, D-140) `bank` output pinned by its own golden fingerprints (D-141);
//! * the onset rule never changes the keep weights (design §4.5);
//! * kept path level-matched to plain playback (D-016), also for partial splits.
//!
//! Every assertion prints the numbers it checks.
mod common;
use common::*;
use hrtf_core::levels::*;
use hrtf_core::{Layout, RenderConfig, Renderer, UpmixMode, UpmixParams};

fn cfg(b: usize, mode: UpmixMode) -> RenderConfig {
    let mut c = bank_cfg(Layout::Stereo, true, b);
    c.upmix_params.mode = mode;
    c
}

/// "Binaural" stereo as a game's binaural renderer would deliver it (headphone-ready, i.e.
/// diffuse-field equalised, like the location-baseline class 3 items): `x` convolved with
/// the KEMAR HRIR pair at (az, el) times the DF EQ, circularly (period = x.len()), so
/// steady-state level tests stay periodic.
fn binauralise(x: &[f32], az: f64, el: f64) -> [Vec<f32>; 2] {
    let m = kemar().set.nearest(az, el);
    circ_conv(x, &[composite(m, 0, 1.0), composite(m, 1, 1.0)])
}

/// Raw KEMAR HRIR pair, no DF EQ (fingerprint input; kept as generated for the pre-v2
/// golden values).
fn binauralise_raw(x: &[f32], az: f64, el: f64) -> [Vec<f32>; 2] {
    let set = &kemar().set;
    let m = set.nearest(az, el);
    circ_conv(x, &[set.ir(m, 0).to_vec(), set.ir(m, 1).to_vec()])
}

fn circ_conv(x: &[f32], irs: &[Vec<f64>; 2]) -> [Vec<f32>; 2] {
    let n = x.len();
    let xd: Vec<f64> = x.iter().map(|v| *v as f64).collect();
    let mut out = [vec![0.0f32; n], vec![0.0f32; n]];
    for (ear, o) in out.iter_mut().enumerate() {
        let y = hrtf_core::conv::convolve_f64(&xd, &irs[ear]);
        let mut acc = vec![0.0f64; n];
        for (i, v) in y.iter().enumerate() {
            acc[i % n] += v;
        }
        for (d, s) in o.iter_mut().zip(acc) {
            *d = s as f32;
        }
    }
    out
}

/// Per-block keep weights of every band over the whole signal.
fn keep_trace(r: &mut Renderer, l: &[f32], rr: &[f32]) -> Vec<Vec<f32>> {
    let b = r.block();
    let (mut ol, mut or) = (vec![0.0f32; b], vec![0.0f32; b]);
    let mut t = Vec::new();
    for k in 0..l.len() / b {
        r.process(
            &[&l[k * b..(k + 1) * b], &rr[k * b..(k + 1) * b]],
            &mut ol,
            &mut or,
        );
        t.push(
            r.upmixer()
                .unwrap()
                .estimates()
                .iter()
                .map(|e| e.w_keep)
                .collect(),
        );
    }
    t
}

fn fnv(acc: u64, x: &[f32]) -> u64 {
    x.iter().fold(acc, |h, v| {
        v.to_bits()
            .to_le_bytes()
            .iter()
            .fold(h, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3))
    })
}

/// Lateral binaural sources: after warm-up every band is (almost) fully kept, and the
/// output is close to passthrough mode (= plain playback through the LR4 allpass + keep
/// delay): ITD (cross-correlation lag) and per-ear level unchanged. Relocate moves them.
/// White and pink noise. Known limits (open, docs/DESIGN-upmix-v2.md §7): with WHITE noise,
/// (90, 0)'s top band (cross-spectrum ~45 % real) stays ~40 % relocated, and (-120, 20)
/// without the DF EQ has a mostly real cross-spectrum below ~2.5 kHz (mean keep 0.3-0.7).
#[test]
fn binaural_source_passes_through() {
    let n = 49152;
    let white = noise(n, 11, 0.3);
    let np = period_for(FS);
    let pink = periodic_comb(Shape::pink(), np, FS, 12, 0.3, (1, 0));
    let pink: Vec<f32> = (0..n).map(|i| pink[i % np]).collect();
    for &b in &[64usize, 128, 256] {
        for &(az, el, x) in &[
            (60.0, 0.0, &white),
            (150.0, 40.0, &white),
            (30.0, 0.0, &white),
            (90.0, 0.0, &pink),
            (-120.0, 20.0, &pink),
            (120.0, 0.0, &pink),
        ] {
            let [l, r] = binauralise(x, az, el);
            let mut auto = Renderer::new(kemar(), FS, cfg(b, UpmixMode::Auto)).unwrap();
            let tr = keep_trace(&mut auto, &l, &r);
            let warm = (0.2 * FS) as usize / b;
            let mean: f64 = tr[warm..].iter().flatten().map(|w| *w as f64).sum::<f64>()
                / (tr[warm..].len() * tr[0].len()) as f64;
            let mut a2 = Renderer::new(kemar(), FS, cfg(b, UpmixMode::Auto)).unwrap();
            let mut pt = Renderer::new(kemar(), FS, cfg(b, UpmixMode::Passthrough)).unwrap();
            let mut rl = Renderer::new(kemar(), FS, cfg(b, UpmixMode::Relocate)).unwrap();
            let ya = run(&mut a2, &[l.clone(), r.clone()]);
            let yp = run(&mut pt, &[l.clone(), r.clone()]);
            let yr = run(&mut rl, &[l.clone(), r.clone()]);
            let s0 = (0.25 * FS) as usize;
            let res = |y: &(Vec<f32>, Vec<f32>)| {
                let e: f64 = (s0..n)
                    .map(|i| {
                        let (d0, d1) = (y.0[i] - yp.0[i], y.1[i] - yp.1[i]);
                        (d0 as f64).powi(2) + (d1 as f64).powi(2)
                    })
                    .sum();
                10.0 * (e / (energy(&yp.0[s0..]) + energy(&yp.1[s0..]))).log10()
            };
            let (ra, rr_) = (res(&ya), res(&yr));
            let lag_in = itd_lag(&l[s0..], &r[s0..], 48);
            let lag_out = itd_lag(&ya.0[s0..], &ya.1[s0..], 48);
            let lv = [
                10.0 * (energy(&ya.0[s0..]) / energy(&l[s0..])).log10(),
                10.0 * (energy(&ya.1[s0..]) / energy(&r[s0..])).log10(),
            ];
            println!(
                "B={b} ({az},{el}): mean w_keep {mean:.3}, auto vs passthrough {ra:.1} dB \
                 (relocate {rr_:.1} dB), ITD lag in {lag_in} out {lag_out}, level {:+.2}/{:+.2} dB",
                lv[0], lv[1]
            );
            assert!(mean > 0.9, "mean keep {mean}");
            assert!(ra < rr_ - 10.0, "residual {ra} dB vs relocate {rr_} dB");
            assert_eq!(lag_in, lag_out);
            assert!(lv.iter().all(|v| v.abs() < 0.5), "level {lv:?}");
        }
    }
}

/// Coincident amplitude pans (cp_lin, also with uncorrelated ambience at DAR -3 dB) carry
/// no keep evidence: w_keep == 0 in every band and block, and the auto output is
/// bit-identical to relocate (the pre-v2 path).
///
/// D-071 (Stage 1.1, needs Opus/owner sign-off): with the ambience, pan and ambience START
/// TOGETHER from silence; one frame cannot tell that mixture from a binaural onset (finding 1;
/// measured), and low confidence falls toward passthrough, so the first blocks may be kept.
/// For amb = 1 the test therefore asserts w == 0 from the end of that start-up transient on
/// (<= 6 blocks, KEEP_DECIDE_FRAMES, + one 30 ms release) and bit-identity once it has left the FDLs (16384
/// samples later). amb = 0 (pure pans) is unchanged: w == 0 everywhere, bit-identical.
#[test]
fn cp_lin_pan_still_relocated() {
    let n = 32768;
    let s = noise(n, 21, 0.3);
    let al = noise(n, 22, 0.3);
    let ar = noise(n, 23, 0.3);
    for &b in &[64usize, 128, 256] {
        for &az in &[-90.0f64, -45.0, 0.0, 30.0, 75.0] {
            for amb in [0.0f32, 1.0] {
                let phi = std::f64::consts::FRAC_PI_4 * (1.0 - az / 90.0);
                let (gl, gr) = (phi.cos() as f32, phi.sin() as f32);
                let l: Vec<f32> = (0..n).map(|i| gl * s[i] + amb * al[i]).collect();
                let r: Vec<f32> = (0..n).map(|i| gr * s[i] + amb * ar[i]).collect();
                let mut a = Renderer::new(kemar(), FS, cfg(b, UpmixMode::Auto)).unwrap();
                let tr = keep_trace(&mut a, &l, &r);
                // Start-up transient (amb = 1 only, D-071): blocks with any w > 0.
                let settle = tr
                    .iter()
                    .rposition(|w| w.iter().any(|v| *v > 0.0))
                    .map_or(0, |k| k + 1);
                let lim = if amb > 0.0 {
                    6 + (0.03 * FS / b as f64).ceil() as usize + 1
                } else {
                    0
                };
                let maxw = tr[lim.min(tr.len())..]
                    .iter()
                    .flatten()
                    .fold(0.0f32, |m, w| m.max(*w));
                let mut a2 = Renderer::new(kemar(), FS, cfg(b, UpmixMode::Auto)).unwrap();
                let mut rl = Renderer::new(kemar(), FS, cfg(b, UpmixMode::Relocate)).unwrap();
                let ya = run(&mut a2, &[l.clone(), r.clone()]);
                let yr = run(&mut rl, &[l.clone(), r.clone()]);
                let from = if amb > 0.0 { lim * b + 16384 } else { 0 };
                let same = ya.0[from..] == yr.0[from..] && ya.1[from..] == yr.1[from..];
                println!(
                    "B={b} az {az:+} amb {amb}: start-up keep blocks {settle} (allowed {lim}), max w_keep after {maxw}, bit-identical from {from}: {same}"
                );
                assert!(settle <= lim);
                assert_eq!(maxw, 0.0);
                assert!(same);
            }
        }
    }
}

/// `bank` synthesis output pinned bit for bit (D-141): relocate AND auto on the shared
/// fingerprint input (FNV-1a over the output f32 bits, development host 2026-11-08; another
/// CPU whose FFT library picks another SIMD kernel may change the low bits: regenerate, never
/// loosen to a tolerance).
#[test]
fn bank_golden_fingerprints() {
    const GOLDEN: [(usize, u64, u64); 3] = [
        (64, 0xf1c4_b34f_5d8c_bf1e, 0x33b5_3695_3be6_d57c),
        (128, 0xf8d5_ef9a_d890_4324, 0x4978_4531_5b43_2a38),
        (256, 0xa16c_d242_e14a_1c26, 0xe809_a657_37d7_6ae3),
    ];
    let mut bad = Vec::new();
    for &(b, want_rel, want_auto) in &GOLDEN {
        let rel = mode_fingerprint(b, UpmixMode::Relocate);
        let auto = mode_fingerprint(b, UpmixMode::Auto);
        println!("B={b}: bank relocate {rel:#018x} auto {auto:#018x}");
        if rel != want_rel || auto != want_auto {
            bad.push(b);
        }
    }
    assert!(bad.is_empty(), "bank fingerprints changed at B={bad:?}");
}

/// Inputs: a binaural source (keep-heavy in auto), then independent noise with a click.
fn mode_fingerprint(b: usize, mode: UpmixMode) -> u64 {
    let n = 64 * 256;
    let x = noise(n, 31, 0.3);
    let [bl, br] = binauralise_raw(&x, 60.0, 0.0);
    let mut l = bl;
    let mut r = br;
    l.extend(noise(n, 32, 0.3));
    r.extend(noise(n, 33, 0.3));
    l[n + 5000] = 0.9;
    // The goldens are the pre-D-240 pan law (`pan_center = 1`, bit-identical).
    let mut c = cfg(b, mode);
    c.upmix_params.pan_center = 1.0;
    let mut rl = Renderer::new(kemar(), FS, c).unwrap();
    let (ol, or) = run(&mut rl, &[l, r]);
    fnv(fnv(0xcbf2_9ce4_8422_2325, &ol), &or)
}

/// Design §4.5: the onset rule only changes the direction estimate. A binaural (pink)
/// burst train (loud onsets every 150 ms over a quiet binaural bed, -30 dB) gives the SAME keep weights,
/// bit for bit, with the onset rule on and off, and the kept content's ITD is unchanged.
#[test]
fn onset_does_not_move_kept_content() {
    let n = 49152;
    let np = period_for(FS);
    let bed = periodic_comb(Shape::pink(), np, FS, 41, 0.02, (1, 0));
    let burst = periodic_comb(Shape::pink(), np, FS, 42, 0.6, (1, 0));
    let mut x: Vec<f32> = (0..n).map(|i| bed[i % np]).collect();
    let burst: Vec<f32> = (0..n).map(|i| burst[i % np]).collect();
    for k in 0..n {
        if k % 7200 < 600 {
            x[k] += burst[k];
        }
    }
    for &b in &[64usize, 128, 256] {
        let [l, r] = binauralise(&x, 75.0, 0.0);
        let mut on = cfg(b, UpmixMode::Auto);
        on.upmix_params.onset_db = 3.0;
        let mut off = on;
        off.upmix_params.onset_db = 0.0;
        let mut r_on = Renderer::new(kemar(), FS, on).unwrap();
        let mut r_off = Renderer::new(kemar(), FS, off).unwrap();
        let t_on = keep_trace(&mut r_on, &l, &r);
        let t_off = keep_trace(&mut r_off, &l, &r);
        let mut r2 = Renderer::new(kemar(), FS, on).unwrap();
        let mut blend_max = 0.0f32;
        let bb = b;
        let (mut ol, mut or) = (vec![0.0f32; n], vec![0.0f32; n]);
        for k in 0..n / bb {
            let s = k * bb..(k + 1) * bb;
            r2.process(
                &[&l[s.clone()], &r[s.clone()]],
                &mut ol[s.clone()],
                &mut or[s],
            );
            blend_max = blend_max.max(r2.upmixer().unwrap().onset_blend());
        }
        let s0 = (0.25 * FS) as usize;
        let (li, lo) = (
            itd_lag(&l[s0..], &r[s0..], 48),
            itd_lag(&ol[s0..], &or[s0..], 48),
        );
        let mean: f64 = t_on.iter().flatten().map(|w| *w as f64).sum::<f64>()
            / (t_on.len() * t_on[0].len()) as f64;
        println!(
            "B={b}: onset blend max {blend_max:.2}, keep weights identical {}, mean keep {mean:.3}, \
             ITD lag in {li} out {lo}",
            t_on == t_off
        );
        assert!(blend_max > 0.5, "the onset rule must actually fire");
        assert!(t_on == t_off);
        assert!(mean > 0.85);
        assert_eq!(li, lo);
    }
}

/// Kept-path level (D-016): the Calibrator's keep gain is 1 to 0.01 dB (LP + HP of the
/// LR4 split is an allpass when both branches share the delay); passthrough mode equals
/// plain playback within 0.1 dB per ear on decorrelated pink, coherent pink and binaural
/// pink; auto on binaural pink within 0.5 dB (the upmix bound). Forced partial splits:
/// `render::tests::partial_split_level_probe` (needs a crate-internal hook).
#[test]
fn kept_path_level_matches_plain_playback() {
    let h = kemar();
    let n = period_for(FS);
    let p1 = periodic_comb(Shape::pink(), n, FS, 51, NOISE_RMS, (1, 0));
    let p2 = periodic_comb(Shape::pink(), n, FS, 52, NOISE_RMS, (1, 0));
    let [bl, br] = binauralise(&p1, 60.0, 0.0);
    let db2 = |o: [f64; 2], r: [f64; 2]| {
        [
            10.0 * (o[0] / r[0]).log10(),
            10.0 * (o[1] / r[1]).log10(),
            10.0 * ((o[0] + o[1]) / (r[0] + r[1])).log10(),
        ]
    };
    for &b in &[64usize, 128, 256] {
        let up = Renderer::new(h, FS, cfg(b, UpmixMode::Auto)).unwrap();
        let g = up.upmixer().unwrap().keep_gain();
        println!("B={b}: keep gain {:+.4} dB", db(g));
        assert!(db(g).abs() < 0.01);
        let cases: [(&str, Vec<f32>, Vec<f32>); 3] = [
            ("decorrelated pink", p1.clone(), p2.clone()),
            ("coherent pink", p1.clone(), p1.clone()),
            ("binaural pink", bl.clone(), br.clone()),
        ];
        for (name, l, r) in &cases {
            let (o, rf) =
                powers(h, cfg(b, UpmixMode::Passthrough), &[l.clone(), r.clone()]).unwrap();
            let d = db2(o, rf);
            println!("B={b} passthrough {name}: {:+.3}/{:+.3} dB", d[0], d[1]);
            assert!(d[0].abs() < 0.1 && d[1].abs() < 0.1);
        }
        let (o, rf) = powers(h, cfg(b, UpmixMode::Auto), &[bl.clone(), br.clone()]).unwrap();
        let d = db2(o, rf);
        println!("B={b} auto binaural pink: {:+.3}/{:+.3} dB", d[0], d[1]);
        assert!(d[0].abs() <= 0.5 && d[1].abs() <= 0.5);
    }
}

/// Mode switch plumbing: invalid keep parameters are rejected at setup.
#[test]
fn keep_params_validated() {
    for bad in [
        UpmixParams {
            keep_im_lo: 0.5,
            keep_im_hi: 0.4,
            ..Default::default()
        },
        UpmixParams {
            keep_hysteresis: 0.5,
            ..Default::default()
        },
        UpmixParams {
            keep_coupling: 1.5,
            ..Default::default()
        },
        UpmixParams {
            keep_smoothing_ms: f64::NAN,
            ..Default::default()
        },
    ] {
        let mut c = bank_cfg(Layout::Stereo, true, 128);
        // Keep the config's synthesis (bank in the generated bank_* copy).
        c.upmix_params = UpmixParams {
            synth: c.upmix_params.synth,
            ..bad
        };
        assert!(Renderer::new(kemar(), FS, c).is_err());
    }
    assert_eq!(UpmixParams::default().mode, UpmixMode::Auto);
    for m in [UpmixMode::Auto, UpmixMode::Relocate, UpmixMode::Passthrough] {
        assert_eq!(UpmixMode::parse(m.name()), Some(m));
    }
}

// ---- D-140: this file is a generated copy of `upmix_v2.rs` run with `upmix_synth = bank`
// (same gates). Regenerate with the snippet in evidence/edge-fix-progress.md.
#[allow(dead_code)]
fn bank_cfg(l: hrtf_core::Layout, upmix: bool, b: usize) -> hrtf_core::RenderConfig {
    let mut c = hrtf_core::RenderConfig::new(l, upmix, b);
    c.upmix_params.synth = hrtf_core::UpmixSynth::Bank;
    c
}
#[allow(dead_code)]
fn bank_nosplit(l: hrtf_core::Layout, upmix: bool, b: usize) -> hrtf_core::RenderConfig {
    let mut c = cfg_nosplit(l, upmix, b);
    c.upmix_params.synth = hrtf_core::UpmixSynth::Bank;
    c
}
