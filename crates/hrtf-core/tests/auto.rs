//! `layout = "auto"` (D-250..D-256, `hrtf_core::auto`): steady states are the fixed
//! renderers bit for bit; switching rules; exact-copy surrounds; dither; no flapping.
mod common;
use common::*;
use hrtf_core::{AutoParams, AutoRenderer, Detected, Layout, RenderConfig, Renderer};

const BLOCKS: [usize; 3] = [64, 128, 256];

fn auto(b: usize, p: AutoParams) -> AutoRenderer {
    AutoRenderer::new(kemar(), FS, RenderConfig::new(Layout::Stereo, true, b), p).unwrap()
}

fn fixed(layout: Layout, b: usize) -> Renderer {
    let upmix = layout == Layout::Stereo;
    Renderer::new(kemar(), FS, RenderConfig::new(layout, upmix, b)).unwrap()
}

/// Run the auto renderer; also the detected mode after every block.
fn run_auto(r: &mut AutoRenderer, x: &[Vec<f32>]) -> (Vec<f32>, Vec<f32>, Vec<Detected>) {
    let b = r.block();
    let n = x[0].len();
    assert_eq!(n % b, 0);
    assert_eq!(x.len(), 8);
    let (mut ol, mut or) = (vec![0.0; n], vec![0.0; n]);
    let mut det = Vec::new();
    for k in 0..n / b {
        let refs: Vec<&[f32]> = x.iter().map(|c| &c[k * b..(k + 1) * b]).collect();
        r.process(
            &refs,
            &mut ol[k * b..(k + 1) * b],
            &mut or[k * b..(k + 1) * b],
        );
        det.push(r.detected());
    }
    assert!(!r.fault());
    (ol, or, det)
}

fn silence(n: usize) -> Vec<f32> {
    vec![0.0; n]
}

/// 8 channels from (channel index, signal) pairs, the rest silent.
fn ch8(n: usize, set: &[(usize, &[f32])]) -> Vec<Vec<f32>> {
    let mut x = vec![silence(n); 8];
    for (c, s) in set {
        x[*c][..s.len()].copy_from_slice(s);
    }
    x
}

/// `x` delayed by `at` samples, total length `n`.
fn at(n: usize, at: usize, x: &[f32]) -> Vec<f32> {
    let mut y = silence(n);
    let m = x.len().min(n - at);
    y[at..at + m].copy_from_slice(&x[..m]);
    y
}

fn secs(b: usize, s: f64) -> usize {
    ((s * FS) as usize).div_ceil(b) * b
}

/// Worst sample difference in dB re the reference peak.
fn diff_db(a: &[f32], r: &[f32]) -> f64 {
    let pk = r.iter().fold(0.0f64, |m, v| m.max(v.abs() as f64));
    let d = a
        .iter()
        .zip(r)
        .fold(0.0f64, |m, (x, y)| m.max((*x as f64 - *y as f64).abs()));
    db(d / pk.max(1e-30))
}

#[test]
fn stereo_content_is_bit_identical_to_the_stereo_layout() {
    for b in BLOCKS {
        let n = secs(b, 1.5);
        // A pan, then independent noise, with a silent stretch between.
        let a = noise(n / 3, 1, 0.4);
        let mut l = silence(n);
        let mut r = silence(n);
        for i in 0..n / 3 {
            l[i] = a[i] * 0.9;
            r[i] = a[i] * 0.3;
        }
        let (c, d) = (noise(n / 3, 2, 0.3), noise(n / 3, 3, 0.3));
        l[n - n / 3..].copy_from_slice(&c);
        r[n - n / 3..].copy_from_slice(&d);
        let (wl, wr) = run(&mut fixed(Layout::Stereo, b), &[l.clone(), r.clone()]);
        let mut au = auto(b, AutoParams::default());
        let (yl, yr, det) = run_auto(&mut au, &ch8(n, &[(0, &l), (1, &r)]));
        assert!(yl == wl && yr == wr, "B={b}: stereo content differs");
        assert!(det.iter().all(|d| *d == Detected::Stereo));
        assert_eq!(au.transitions(), 0);
    }
}

#[test]
fn surround_from_silence_is_bit_identical_to_the_fixed_layouts() {
    for b in BLOCKS {
        let n = secs(b, 1.0);
        let lead = 5 * b + b; // starts on a block edge after silence
        let sig: Vec<Vec<f32>> = (0..8)
            .map(|c| at(n, lead, &noise(n, 10 + c as u64, 0.2)))
            .collect();
        // 7.1: all eight channels.
        let (wl, wr) = run(&mut fixed(Layout::Surround71, b), &sig);
        let mut au = auto(b, AutoParams::default());
        let (yl, yr, det) = run_auto(&mut au, &sig);
        assert!(yl == wl && yr == wr, "B={b}: 7.1 differs");
        assert_eq!(*det.last().unwrap(), Detected::Surround71);
        // 5.1 on RL/RR (PipeWire, Wine SPEAKER_5POINT1) and on SL/SR (_SURROUND).
        let six: Vec<Vec<f32>> = sig[..6].to_vec();
        let (wl, wr) = run(&mut fixed(Layout::Surround51, b), &six);
        for pair in [4usize, 6] {
            let mut x = vec![silence(n); 8];
            x[..4].clone_from_slice(&sig[..4]);
            x[pair] = sig[4].clone();
            x[pair + 1] = sig[5].clone();
            let mut au = auto(b, AutoParams::default());
            let (yl, yr, det) = run_auto(&mut au, &x);
            assert!(yl == wl && yr == wr, "B={b} pair {pair}: 5.1 differs");
            assert_eq!(*det.last().unwrap(), Detected::Surround51);
            assert_eq!(au.transitions(), 1);
        }
    }
}

/// A surround stream whose fronts play alone for longer than the quiet time: nothing
/// changes while anything sounds (still the fixed 5.1 render, bit for bit). After a gap
/// it is demoted, and the next stereo content is the stereo node's render from reset.
#[test]
fn fronts_alone_never_demote_while_sounding_and_gap_demotes() {
    let p = AutoParams {
        demote_quiet_s: 0.5,
        ..AutoParams::default()
    };
    for b in BLOCKS {
        let part = secs(b, 0.3);
        let front_only = secs(b, 2.0);
        let gap = secs(b, 0.6);
        let tail = secs(b, 0.5);
        let n = part + front_only + gap + tail;
        let fl = noise(part + front_only, 1, 0.3);
        let fr = noise(part + front_only, 2, 0.3);
        let fc = noise(part, 3, 0.3);
        let rl = noise(part, 4, 0.3);
        let st0 = part + front_only + gap;
        let (sl, sr) = (noise(tail, 5, 0.3), noise(tail, 6, 0.3));
        let mut x = ch8(n, &[(0, &fl), (1, &fr), (2, &fc), (4, &rl)]);
        x[0][st0..].copy_from_slice(&sl);
        x[1][st0..].copy_from_slice(&sr);
        let mut au = auto(b, p);
        let (yl, yr, det) = run_auto(&mut au, &x);
        // Up to the end of the gap: fixed 5.1.
        let six: Vec<Vec<f32>> = x[..6].iter().map(|c| c[..st0].to_vec()).collect();
        let (wl, wr) = run(&mut fixed(Layout::Surround51, b), &six);
        assert!(
            yl[..st0] == wl[..] && yr[..st0] == wr[..],
            "B={b}: 5.1 part"
        );
        let k_front_end = (part + front_only) / b;
        assert!(det[..k_front_end]
            .iter()
            .all(|d| *d == Detected::Surround51));
        assert_eq!(det[st0 / b - 1], Detected::Stereo, "B={b}: gap must demote");
        // After the gap: the stereo layout from a fresh start.
        let (wl, wr) = run(&mut fixed(Layout::Stereo, b), &[sl.clone(), sr.clone()]);
        assert!(
            yl[st0..] == wl[..] && yr[st0..] == wr[..],
            "B={b}: stereo part"
        );
        assert_eq!(au.transitions(), 2);
    }
}

/// Promotion while the fronts sound: before it the stereo render; the surround onset is
/// rendered from its first sample; the fronts are a plain input crossfade between the two
/// engines (reference built from the fixed renderers); afterwards exactly fixed 5.1.
#[test]
fn promotion_keeps_the_onset_and_crossfades_the_fronts() {
    let p = AutoParams::default();
    for b in BLOCKS {
        let n = secs(b, 2.0);
        let on = secs(b, 0.7) + b / 2 + 3; // mid-block onset
        let (fl, fr) = (noise(n, 1, 0.3), noise(n, 2, 0.3));
        let mut click = silence(n);
        click[on] = 0.9;
        let rl = at(n, on, &noise(n - on, 3, 0.3));
        let x = ch8(n, &[(0, &fl), (1, &fr), (4, &rl), (5, &click)]);
        let mut au = auto(b, p);
        let fade = au.info().fade_samples;
        let (yl, yr, det) = run_auto(&mut au, &x);
        let kb = on / b; // block of the onset
        assert!(det[..kb].iter().all(|d| *d == Detected::Stereo));
        assert_eq!(
            det[kb],
            Detected::Surround51,
            "B={b}: promote in the same block"
        );
        assert_eq!(au.transitions(), 1);
        // (a) before the onset block: the stereo layout.
        let (sl, sr) = run(&mut fixed(Layout::Stereo, b), &[fl.clone(), fr.clone()]);
        assert!(yl[..kb * b] == sl[..kb * b] && yr[..kb * b] == sr[..kb * b]);
        // (b) reference: stereo(F (1 - s)) + 5.1(F s, rears as they are).
        let s: Vec<f32> = (0..n)
            .map(|i| {
                let k = (i + 1).saturating_sub(kb * b);
                (k.min(fade) as f32) / fade as f32
            })
            .collect();
        let mul = |x: &[f32], f: &dyn Fn(f32) -> f32| -> Vec<f32> {
            x.iter().zip(&s).map(|(v, s)| v * f(*s)).collect()
        };
        let (al, ar) = run(
            &mut fixed(Layout::Stereo, b),
            &[mul(&fl, &|s| 1.0 - s), mul(&fr, &|s| 1.0 - s)],
        );
        let (bl, br) = run(
            &mut fixed(Layout::Surround51, b),
            &[
                mul(&fl, &|s| s),
                mul(&fr, &|s| s),
                silence(n),
                silence(n),
                rl.clone(),
                click.clone(),
            ],
        );
        let rl_: Vec<f32> = al.iter().zip(&bl).map(|(a, c)| a + c).collect();
        let rr_: Vec<f32> = ar.iter().zip(&br).map(|(a, c)| a + c).collect();
        let (dl, dr) = (diff_db(&yl, &rl_), diff_db(&yr, &rr_));
        println!("B={b}: promotion vs crossfade reference {dl:.1} / {dr:.1} dB");
        assert!(dl < -110.0 && dr < -110.0, "B={b}: {dl:.1} / {dr:.1} dB");
        // (c) once every tail has rung out: exactly the fixed 5.1 render of the input.
        let six: Vec<Vec<f32>> = x[..6].to_vec();
        let (wl, wr) = run(&mut fixed(Layout::Surround51, b), &six);
        let from = on + secs(b, 1.0);
        assert!(
            yl[from..] == wl[from..] && yr[from..] == wr[from..],
            "B={b}"
        );
        // (d) the click's own contribution starts where the fixed renderer puts it: the
        // render with and without the click differs first at the same sample.
        let x0 = ch8(n, &[(0, &fl), (1, &fr), (4, &rl)]);
        let (zl, _, _) = run_auto(&mut auto(b, p), &x0);
        let mut six0 = six.clone();
        six0[5] = silence(n);
        let (vl, _) = run(&mut fixed(Layout::Surround51, b), &six0);
        let sub =
            |a: &[f32], c: &[f32]| -> Vec<f32> { a.iter().zip(c).map(|(p, q)| p - q).collect() };
        let (mine, want) = (sub(&yl, &zl), sub(&wl, &vl));
        let k0 = kb * b;
        assert!(want[..k0].iter().all(|v| *v == 0.0) && mine[..k0].iter().all(|v| *v == 0.0));
        let d = diff_db(&mine[k0..on + 2 * b], &want[k0..on + 2 * b]);
        println!("B={b}: click contribution vs fixed 5.1 {d:.1} dB");
        assert!(d < -100.0, "B={b}: click contribution differs {d:.1} dB");
    }
}

/// RL == FL, RR == FR (and the same on SL/SR): a duplicated stereo source. Rendered once,
/// by the stereo upmix, exactly like the stereo layout. A later centre channel promotes;
/// the copies fade in and the result settles on the literal fixed render.
#[test]
fn exact_copy_surrounds_are_stereo_until_real_surround_arrives() {
    for b in BLOCKS {
        let n = secs(b, 2.5);
        let on = secs(b, 0.8);
        let (fl, fr) = (noise(n, 1, 0.25), noise(n, 2, 0.25));
        for pairs in [&[4usize][..], &[4, 6][..]] {
            let mut x = ch8(n, &[(0, &fl), (1, &fr)]);
            for &pc in pairs {
                x[pc] = fl.clone();
                x[pc + 1] = fr.clone();
            }
            let mut au = auto(b, AutoParams::default());
            let (yl, yr, det) = run_auto(&mut au, &x);
            let (sl, sr) = run(&mut fixed(Layout::Stereo, b), &[fl.clone(), fr.clone()]);
            assert!(
                yl == sl && yr == sr,
                "B={b} {pairs:?}: copies must be dropped"
            );
            assert!(det.iter().all(|d| *d == Detected::Stereo));
            // Now with a centre channel from `on`.
            x[2] = at(n, on, &noise(n - on, 3, 0.25));
            let mut au = auto(b, AutoParams::default());
            let (yl, yr, det) = run_auto(&mut au, &x);
            assert!(yl[..on] == sl[..on] && yr[..on] == sr[..on]);
            let layout = if pairs.len() == 2 {
                Layout::Surround71
            } else {
                Layout::Surround51
            };
            let want = if pairs.len() == 2 {
                Detected::Surround71
            } else {
                Detected::Surround51
            };
            assert_eq!(det[on / b], want);
            assert_eq!(*det.last().unwrap(), want);
            let lit: Vec<Vec<f32>> = x[..layout.channels()].to_vec();
            let (wl, wr) = run(&mut fixed(layout, b), &lit);
            let from = on + secs(b, 1.2);
            assert!(
                yl[from..] == wl[from..] && yr[from..] == wr[from..],
                "B={b} {pairs:?}: literal render after the fade"
            );
            // No step when the copies come in: the fade-in is continuous, so the output
            // around the promotion stays within the levels before / after it.
            let pk = |v: &[f32]| v.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            let around = pk(&yl[on..on + 4 * b]);
            assert!(around < 1.5 * pk(&yl[..on]).max(pk(&wl[from..])), "B={b}");
        }
    }
}

/// 16-bit dither (+-1 LSB) on every non-front channel is not surround evidence: the
/// fronts keep the stereo upmix, and the dither itself is still rendered (no gate).
#[test]
fn dither_on_surround_channels_keeps_the_stereo_upmix() {
    let b = 128;
    let n = secs(b, 1.0);
    let lsb = 1.0 / 32768.0;
    let (fl, fr) = (noise(n, 1, 0.3), noise(n, 2, 0.3));
    let mut x = ch8(n, &[(0, &fl), (1, &fr)]);
    for (c, ch) in x.iter_mut().enumerate().skip(2) {
        *ch = noise(n, 20 + c as u64, 1.0)
            .iter()
            .map(|v| (v * 1.5).round() * lsb)
            .collect();
    }
    let mut au = auto(b, AutoParams::default());
    let (yl, yr, det) = run_auto(&mut au, &x);
    assert!(det.iter().all(|d| *d == Detected::Stereo));
    assert_eq!(au.transitions(), 0);
    let (sl, sr) = run(&mut fixed(Layout::Stereo, b), &[fl.clone(), fr.clone()]);
    // The dither goes through the 5.1 set (both pairs at +-110 deg).
    let mut six: Vec<Vec<f32>> = vec![silence(n); 6];
    six[2] = x[2].clone();
    six[3] = x[3].clone();
    for e in 0..2 {
        six[4 + e] = x[4 + e].iter().zip(&x[6 + e]).map(|(a, c)| a + c).collect();
    }
    let (dl, dr) = run(&mut fixed(Layout::Surround51, b), &six);
    let wl: Vec<f32> = sl.iter().zip(&dl).map(|(a, c)| a + c).collect();
    let wr: Vec<f32> = sr.iter().zip(&dr).map(|(a, c)| a + c).collect();
    assert!(
        yl == wl && yr == wr,
        "dither must be rendered, fronts unchanged"
    );
    assert!(energy(&dl) > 0.0);
}

/// 5.1 first, the second pair later: one more transition, then exactly fixed 7.1.
#[test]
fn second_pair_promotes_to_71_once() {
    for b in BLOCKS {
        let n = secs(b, 3.0);
        let on = secs(b, 0.6);
        let mut x: Vec<Vec<f32>> = (0..6).map(|c| noise(n, 30 + c, 0.2)).collect();
        x.push(at(n, on, &noise(n - on, 40, 0.2)));
        x.push(silence(n));
        let mut au = auto(b, AutoParams::default());
        let (yl, yr, det) = run_auto(&mut au, &x);
        assert!(det[..on / b].iter().all(|d| *d == Detected::Surround51));
        assert!(det[on / b..].iter().all(|d| *d == Detected::Surround71));
        assert_eq!(au.transitions(), 2);
        let (wl, wr) = run(&mut fixed(Layout::Surround51, b), &x[..6]);
        assert!(
            yl[..on] == wl[..on] && yr[..on] == wr[..on],
            "B={b}: 5.1 part"
        );
        let (wl, wr) = run(&mut fixed(Layout::Surround71, b), &x);
        let from = on + secs(b, 1.0);
        assert!(
            yl[from..] == wl[from..] && yr[from..] == wr[from..],
            "B={b}"
        );
        // The fade itself: 5.1(x (1 - t)) + 7.1(x t), the new pair straight at +-90 deg.
        let fade = au.info().fade_samples;
        let t: Vec<f32> = (0..n)
            .map(|i| ((i + 1).saturating_sub(on).min(fade) as f32) / fade as f32)
            .collect();
        let mul = |x: &[f32], f: &dyn Fn(f32) -> f32| -> Vec<f32> {
            x.iter().zip(&t).map(|(v, t)| v * f(*t)).collect()
        };
        let mut lo: Vec<Vec<f32>> = x[..6].iter().map(|c| mul(c, &|t| 1.0 - t)).collect();
        lo[3] = silence(n);
        let mut hi: Vec<Vec<f32>> = x[..6].iter().map(|c| mul(c, &|t| t)).collect();
        hi[3] = x[3].clone();
        hi.push(x[6].clone());
        hi.push(x[7].clone());
        let (al, ar) = run(&mut fixed(Layout::Surround51, b), &lo);
        let (bl, br) = run(&mut fixed(Layout::Surround71, b), &hi);
        let rl: Vec<f32> = al.iter().zip(&bl).map(|(a, c)| a + c).collect();
        let rr: Vec<f32> = ar.iter().zip(&br).map(|(a, c)| a + c).collect();
        let (dl, dr) = (diff_db(&yl, &rl), diff_db(&yr, &rr));
        println!("B={b}: 5.1 -> 7.1 vs crossfade reference {dl:.1} / {dr:.1} dB");
        assert!(dl < -110.0 && dr < -110.0, "B={b}: {dl:.1} / {dr:.1} dB");
        // Level stays between the two fixed renders' through the geometry fade.
        let e = |v: &[f32]| energy(&v[on..on + secs(b, 0.1)]);
        let (e51l, _) = run(&mut fixed(Layout::Surround51, b), &x[..6]);
        let r = e(&yl) / e(&wl).max(e(&e51l));
        assert!(r < 1.5 && r > 0.4, "B={b}: energy ratio {r}");
    }
}

/// Surround bursts separated by front-only stretches and short gaps: one promotion, no
/// flapping. The host hint (no stream linked) lets the next gap demote at once.
#[test]
fn no_flapping_and_no_streams_hint() {
    let b = 128;
    let n = secs(b, 6.0);
    let (fl, fr) = (noise(n, 1, 0.3), noise(n, 2, 0.3));
    let mut x = ch8(n, &[(0, &fl), (1, &fr)]);
    // Rear bursts of 50 ms every 0.7 s; the fronts drop out for 0.4 s twice.
    let burst = noise(secs(b, 0.05), 9, 0.3);
    let mut t = secs(b, 0.5);
    while t + burst.len() < n {
        x[4][t..t + burst.len()].copy_from_slice(&burst);
        t += secs(b, 0.7);
    }
    for g in [secs(b, 2.0), secs(b, 4.0)] {
        for ch in x.iter_mut() {
            ch[g..g + secs(b, 0.4)].fill(0.0);
        }
    }
    let mut au = auto(b, AutoParams::default());
    let (_, _, det) = run_auto(&mut au, &x);
    assert_eq!(au.transitions(), 1, "one promotion, nothing else");
    assert_eq!(*det.last().unwrap(), Detected::Surround51);
    // With the hint: silence of the gap time demotes.
    au.set_no_streams(true);
    let z = vec![silence(secs(b, 0.2)); 8];
    let (_, _, det) = run_auto(&mut au, &z);
    assert_eq!(
        *det.last().unwrap(),
        Detected::Surround51,
        "gap not reached"
    );
    let (_, _, det) = run_auto(&mut au, &z);
    assert_eq!(*det.last().unwrap(), Detected::Stereo);
    // Without the hint and without the quiet time: silence alone does not demote.
    let mut au = auto(b, AutoParams::default());
    let (_, _, _) = run_auto(&mut au, &x);
    let (_, _, det) = run_auto(&mut au, &vec![silence(secs(b, 2.0)); 8]);
    assert_eq!(*det.last().unwrap(), Detected::Surround51);
}

#[test]
fn guards_malformed_nonfinite_and_reset() {
    let b = 128;
    let mut au = auto(b, AutoParams::default());
    let x: Vec<Vec<f32>> = (0..8).map(|c| noise(b * 8, c as u64, 0.3)).collect();
    let mut bad = x.clone();
    bad[4][b + 7] = f32::NAN;
    bad[0][3 * b + 1] = f32::INFINITY;
    let n = b * 8;
    let (mut ol, mut or) = (vec![0.0f32; n], vec![0.0f32; n]);
    for k in 0..8 {
        let refs: Vec<&[f32]> = bad.iter().map(|c| &c[k * b..(k + 1) * b]).collect();
        au.process(
            &refs,
            &mut ol[k * b..(k + 1) * b],
            &mut or[k * b..(k + 1) * b],
        );
    }
    assert!(ol.iter().chain(&or).all(|v| v.is_finite()));
    assert_eq!(au.faults().snapshot().nonfinite_input_blocks, 2);
    assert_eq!(au.faults().snapshot().malformed, 0);
    // Malformed call: zero output, counted.
    let refs: Vec<&[f32]> = x.iter().take(6).map(|c| &c[..b]).collect();
    au.process(&refs, &mut ol[..b], &mut or[..b]);
    assert!(ol[..b].iter().all(|v| *v == 0.0));
    assert_eq!(au.faults().snapshot().malformed, 1);
    assert!(au.fault());
    // reset(): back to the initial state, bit-identical to a fresh instance.
    au.reset();
    assert!(!au.fault());
    assert_eq!(au.detected(), Detected::Stereo);
    let (yl, yr, _) = run_auto(&mut au, &x);
    let (wl, wr, _) = run_auto(&mut auto(b, AutoParams::default()), &x);
    assert!(yl == wl && yr == wr);
    assert_eq!(au.latency_samples(), 0);
}

/// A copy pair that stops matching for a moment (one glitched block on a front channel,
/// as in a real capture) does not promote; a copy pair that really becomes its own content
/// promotes after `break_s`. In both cases the difference is rendered from the first block.
#[test]
fn a_glitch_on_a_copy_pair_does_not_promote_and_a_real_break_does() {
    for b in BLOCKS {
        let n = secs(b, 2.0);
        let on = secs(b, 0.6);
        let need = ((0.050 * FS / b as f64).ceil() as usize + 1).max(3);
        let (fl, fr) = (noise(n, 1, 0.25), noise(n, 2, 0.25));

        // (a) glitches: FL zeroed for 1 block, later RR zeroed for 2 blocks.
        let mut x = ch8(n, &[(0, &fl), (1, &fr), (4, &fl), (5, &fr)]);
        x[0][on..on + b].fill(0.0);
        let on2 = on + 40 * b;
        x[5][on2..on2 + 2 * b].fill(0.0);
        let mut au = auto(b, AutoParams::default());
        let (yl, yr, det) = run_auto(&mut au, &x);
        assert!(det.iter().all(|d| *d == Detected::Stereo), "B={b}");
        assert_eq!(au.transitions(), 0, "B={b}");
        // = stereo render of the fronts + the differences at +-110 deg.
        let (sl, sr) = run(&mut fixed(Layout::Stereo, b), &[x[0].clone(), x[1].clone()]);
        let mut six: Vec<Vec<f32>> = vec![silence(n); 6];
        for e in 0..2 {
            six[4 + e] = x[4 + e].iter().zip(&x[e]).map(|(p, f)| p - f).collect();
        }
        assert!(six[4][on..on + b].iter().any(|v| *v != 0.0));
        let (dl, dr) = run(&mut fixed(Layout::Surround51, b), &six);
        let wl: Vec<f32> = sl.iter().zip(&dl).map(|(a, c)| a + c).collect();
        let wr: Vec<f32> = sr.iter().zip(&dr).map(|(a, c)| a + c).collect();
        let (el, er) = (diff_db(&yl, &wl), diff_db(&yr, &wr));
        assert!(el < -110.0 && er < -110.0, "B={b}: {el:.1} {er:.1} dB");
        // Away from the glitches and their tails it is the plain stereo render again.
        assert!(yl[..on] == sl[..on] && yr[..on] == sr[..on], "B={b}");
        let tail = n - b;
        assert!(
            yl[tail..] == sl[tail..] && yr[tail..] == sr[tail..],
            "B={b}"
        );

        // (b) a real break: the rears become their own content at `on`.
        let mut x = ch8(n, &[(0, &fl), (1, &fr), (4, &fl), (5, &fr)]);
        x[4][on..].copy_from_slice(&noise(n - on, 7, 0.25));
        x[5][on..].copy_from_slice(&noise(n - on, 8, 0.25));
        let mut au = auto(b, AutoParams::default());
        let (yl, yr, det) = run_auto(&mut au, &x);
        let k = on / b;
        assert!(
            det[..k + need - 1].iter().all(|d| *d == Detected::Stereo),
            "B={b}"
        );
        assert!(
            det[k + need - 1..]
                .iter()
                .all(|d| *d == Detected::Surround51),
            "B={b}"
        );
        assert_eq!(au.transitions(), 1, "B={b}");
        // Nothing is held back while the break is confirmed: the first differing block is
        // already the stereo render + the difference at +-110 deg.
        let (sl, sr) = run(&mut fixed(Layout::Stereo, b), &[fl.clone(), fr.clone()]);
        let mut six: Vec<Vec<f32>> = vec![silence(n); 6];
        for e in 0..2 {
            six[4 + e] = x[4 + e].iter().zip(&x[e]).map(|(p, f)| p - f).collect();
        }
        let (dl, dr) = run(&mut fixed(Layout::Surround51, b), &six);
        let end = on + (need - 1) * b;
        let wl: Vec<f32> = sl.iter().zip(&dl).map(|(a, c)| a + c).collect();
        let wr: Vec<f32> = sr.iter().zip(&dr).map(|(a, c)| a + c).collect();
        let (el, er) = (
            diff_db(&yl[..end], &wl[..end]),
            diff_db(&yr[..end], &wr[..end]),
        );
        assert!(el < -110.0 && er < -110.0, "B={b}: {el:.1} {er:.1} dB");
        assert!(
            dl[on..on + b].iter().any(|v| v.abs() > 1e-3),
            "B={b}: onset"
        );
        // After the fade: the literal 5.1 render.
        let lit: Vec<Vec<f32>> = x[..6].to_vec();
        let (ll, lr) = run(&mut fixed(Layout::Surround51, b), &lit);
        let from = on + secs(b, 1.2);
        assert!(
            yl[from..] == ll[from..] && yr[from..] == lr[from..],
            "B={b}"
        );
    }
}
