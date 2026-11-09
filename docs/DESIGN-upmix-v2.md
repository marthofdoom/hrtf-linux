# Upmix v2: location-preserving stereo (D-028) — design, 2026-11-03

Status: Stage 1 (classify + passthrough) IMPLEMENTED 2026-11-03, NOT yet Opus-reviewed, no listening yet: see §7,
D-035/D-036, `evidence/upmix-v2-stage1-progress.md`. Stages 2-5 not started. Originally written from
`evidence/location-baseline-2026-11-03.md` (the measured baseline of the pre-v2 upmix) and a thin web check. Tools for the gates exist: `tools/location_eval.py`
(`eval|report|gate|selftest`), `tools/make_game_stereo_signals.py`, `tools/location_baseline.sh`.
(An earlier design agent was cancelled mid-run; its research notes were lost, so section 1 was redone minimally.)

## 1. What stereo from games looks like (research, LOW-MEDIUM confidence; cite-checked only briefly)
- **Proton/Wine mostly delivers stereo.** GE-Proton notes (via GamingOnLinux) say winealsa defaults to 2 channels when it
  sees more than 6, and that `WINEALSA_CHANNELS` (2/6/8) or winecfg's speaker setting is needed to get 5.1/7.1:
  [GE-Proton 10-28](https://gamingonlinux.com/2026/01/ge-proton-10-28-brings-fixes-for-duet-night-abyss-world-of-tanks-games-with-spatial-audio-and-more),
  [CachyOS thread](https://discuss.cachyos.org/t/cachyos-wine-7-1-output/36667),
  [PipeWire issue 1089](https://gitlab.freedesktop.org/pipewire/pipewire/-/issues/1089). So stereo is the dominant path (owner priority confirmed)
  and the optional virtual 7.1 device + `WINEALSA_CHANNELS=8` is how a user gets exact surround instead.
- **Middleware can already output binaural stereo** (Steam Audio for Unity/Unreal/FMOD/Wwise, CrySpatial, OpenAL Soft HRTF):
  [Steam Audio FMOD guide](https://valvesoftware.github.io/steam-audio/doc/fmod/guide.html),
  [Wwise guide](https://valvesoftware.github.io/steam-audio/doc/wwise/guide.html). Such output carries ITD/ILD/spectral cues.
- **OpenAL Soft** has `stereo-mode` (headphones/speakers), HRTF auto-on for headphones, and a UHJ stereo encoding that carries
  surround in phase relations: [alsoftrc.sample](https://git.minetest.io/kcat/openal-soft/src/branch/master/alsoftrc.sample).
- **Not verified:** how often real games ship each class; how SDL/OpenAL/FAudio pick channel counts; whether plain-panned games
  use LPF/reverb as a rear proxy (assumed, not sourced). Treat prevalence as unknown; design so that every class is safe.

## 2. What the baseline says about the current upmix
- Right for exactly one case: amplitude-panned with the cp_lin law (gc 0°). Other pan laws overshoot laterally by 5-20°
  (5.0 downmix by PipeWire: +30-60°).
- **Binaural content is made strictly worse than bypass** (gc 37° vs 0°; rear 180° → front; elevation flattened; FB flips 16%).
- Matrix content (UHJ/PL II) is not decoded by anything (gc 48-67° either way); rare, defer.
- Rear/elevated content delivered by plain stereo panners is information-limited: no system can recover it. Do not try.
- Mixtures: shared coarse estimates drag sources across the median plane (FB flips 0.25 vs 0.00 bypass).
- Ambience: decorrelated beds become IACC 0.48 at about ±110° with spurious elevation (a relocation of directionless content).

## 3. Principle
Render a band at a direction ONLY when the signal proves it was amplitude-panned there. Everything else keeps the
original interaural cues, level-matched, with no second HRTF. A band that is partly both gets a power-complementary split.

## 4. Architecture
Same frequency-domain structure as today (zero added latency, analysis causal, smoothing carried across blocks). New per band/block:

1. **Measure** (extra analysis only, cheap vs the convolutions): coherence γ, level difference (existing), and the
   **inter-channel phase/time offset** Δφ(f) from Im/Re of the L·R* cross-spectrum (existing code uses Re only: reviewer L5).
2. **Classify** into evidence weights, smoothed with hysteresis:
   - `w_pan` high when γ high AND |Δφ| consistent with zero time offset (|τ| below ~50 µs, i.e. coincident amplitude panning).
   - `w_time` when γ high and Δφ is a consistent non-zero delay (ITD-bearing: binaural, spaced-mic, delay panning). → passthrough.
   - `w_diff` when γ low (decorrelated bed). → ambience policy (below).
   - Confidence low → fall toward passthrough, never toward "front".
3. **Split** the band power-complementarily: `x_pan = √w_pan · x`, `x_keep = √(1−w_pan) · x`.
   `x_pan` goes through the existing direction estimate + HRTF placement + diffuse-field EQ (unchanged, level-calibrated).
   `x_keep` goes to the ears as L→left, R→right, **bypassing HRTF and the diffuse-field EQ** (the EQ corrects KEMAR's measurement chain,
   not a game's own HRTF). Level-neutral against plain playback (D-016), re-calibrated by the Calibrator.
4. **Ambience policy** (listening decision, default `keep`): `keep` = pass through (faithful, in-head); `wrap` = today's ±110° bed.
   Baseline shows `wrap` moves directionless content and adds IACC; owner chooses by ear.
5. **Onset rule reconciliation:** the broadband-estimate onset blend stays, but applies ONLY to the direction estimate of
   `x_pan`; it must never re-weight `w_pan/w_time` (that would relocate kept content). Test: onset over a binaural source does not move it.
6. **LF split (250 Hz):** already L→left, R→right, so it is consistent with `keep`; leave unchanged.
7. **Pan-law profile** (owner decision, not auto-detectable): the inverse law assumes cp_lin. Provide profiles
   `cp-lin` (default, current), `x3daudio-linear`, `openal-basic`, `downmix-5.0`; selectable in config and per stream via WirePlumber (M3).
8. **Classification resolution:** start at the existing 8 bands. If mixtures still fail (Stage 3), raise analysis-only resolution
   (e.g. 20-24 bands for `w_*`, gains interpolated across bins); it adds no convolutions, so CPU impact is small.

Modes (hrtf.toml / hrtfctl): `auto` (above, default), `relocate` (today's behaviour), `passthrough` (bypass), plus runtime bypass already in the node.

## 5. Risks / honest costs
- Passthrough content is heard in the head. If a game's own binaural cues are in-head-ish or mismatched to the user's head, we cannot improve them
  without relocating; no direction-preserving externalizer is known (do not invent one).
- Classification errors: a panned source with added reverb/phase decorrelation reads as `w_time`/`w_diff` and stays unprocessed (safe failure: bypass behaviour).
- Delay-panned or Haas content is passed through (correct per D-028).
- The metric is a cue-distance model on KEMAR only, not a perceptual validation; listening is required before declaring done.
- CPU: the passthrough path is cheap; the added analysis is a few per-bin ops. Must stay inside `docs/PERFORMANCE.md` (stereo upmix 2.0/1.1/0.7% at B=64/128/256).

## 6. Staged plan with gates (Opus implements; gate = `tools/location_eval.py gate` against `evidence/location-baseline-2026-11-03/*.json`, classes 1/3/5/6; class 2 informative)
- **Stage 1: classify + passthrough** (`spatial.rs`, `render.rs`). Gates: class 1 cp_lin gc stays 0° (≤1° regression); class 3 gc ≤ 5° and FB = 0 (near bypass); no level regression (existing level tests, D-016); zero allocations; latency unchanged; all existing upmix tests green (retune only with justification in DECISIONS).
- **Stage 2: onset reconciliation + ambience modes.** Gates: onset over binaural source moves it ≤ 3°; class 5 FB ≤ 0.05; ambience `keep` IACC ≈ bypass.
- **Stage 3: mixtures** (finer analysis resolution if needed). Gates: class 5 gc ≤ 15° mean; no source dragged across the median plane in the baseline mixtures.
- **Stage 4: pan-law profiles** (config + `hrtfctl`), then WirePlumber per-stream selection (M3).
- **Stage 5 (optional, only if matrix games turn out to matter):** UHJ/PL II decode.
- Always: fmt, clippy `-D warnings`, `cargo test --release`, re-bench CPU, Opus review of each diff, then a listening session (owner) before M3.

## 7. Stage 1 as built (2026-11-03, D-035/D-036), revised by Stage 1.1 (D-070..D-073) and 1.2 (D-080..D-083; `spatial.rs` `classify`/`split_keep`, `render.rs`, `conv.rs`)
- **Measure** (Auto only; extra analysis, no extra convolution): per bin, one-pole smoothed (`keep_smoothing_ms` 100) L·R*, |L|²,
  |R|²; n = sqrt(P_L P_R). Per band, over a classification range widened to ≥ 2.5 kHz, and over ONE broadband range: power-
  weighted (weight n) means over bins ≥ 300 Hz (no DC/Nyquist, none < -30 dB re the range mean) of |C/n|², (Im C/n)², Re C/n.
  Quadratic (unbiased) estimates against the incoherent floor |C/n|² = R/N_eff (R = 1.42 calibrated): coherence g², non-real
  coherence ν (RMS coherent Im + anti-phase Re beyond one floor), non-real share of the coherent part q = ν/(|Re| + ν_im).
  Significance z by Wilson-Hilferty with the effective bin count m = (Σn)²/Σn². Amplitude pans: Im = 0 exactly.
- **Classify**: e = ramp(z; 3, 5)·ramp(ν; 0.08, 0.15)·ramp(q; 0.30, 0.45)·(1 − mixture veto); veto = a real-positive mean (pan
  part) in a band that is not one coherent source (Re ≥ 0.1-0.2 at 1 − g ≥ 0.25-0.4). A band with significant coherent content
  of its own decides itself; one without it follows the broadband evidence (`keep_coupling`). One-channel bands → 0.
  Classifier onset rule (band power ≥ 6..12 dB over max(smoothed, previous block), two blocks): a fresh frame that is real
  (q ≤ 0.1) relocates at once, any other fresh frame is kept (one frame cannot tell coherent from uncorrelated content); the
  smoothed statistics count from 2 effective frames and may move the target back to relocation only from 6. The direction
  onset rule (§4.5) never sees any of this. Weight: Schmitt target (0.5 ± `keep_hysteresis` 0.2), w slews toward it (full swing
  30 ms, one block at onsets): binary in steady state because a partial split is a comb (D-072). Bands < -40 dB re the loudest hold.
  Stage 1.2: **one-channel onset** (D-080, `one_channel`): the louder channel rises ≥ 6 dB over its smoothed history and dominates
  by ≥ 6 dB, the quieter one holds older content (neither this nor the previous block more than 10 dB under its history: no
  decaying tail, not empty) and the frame's Σ(Im C)² is within 3 σ of what that older content explains (½ Σ P_loud,raw ·
  P_quiet,hist; Re C not below −6 σ): new content in one channel only, i.e. a hard pan over a bed. Tested on the broadband range
  first (gates the bands: a lateral binaural far ear rises somewhere), held one block (target and w frozen) and confirmed by the
  next block (ITD race: a binaural far ear can arrive one block late), then relocated at once. A binaural far ear above the bed
  adds a non-real part far above the model and stays kept. **Real-frame run** (D-081): 3 consecutive blocks whose raw frame is
  real-positive (q_frame ≤ 0.1, frame ≥ −20 dB re its history) set the target to relocation whatever the power-weighted
  (possibly stale) smoothed statistics say: a continuing pan after a louder kept event.
- **Split**: `x_keep = sqrt(w)·x`, `x_pan = a_p(w)·x`, `a_p = −√w ρ + sqrt(wρ² + 1 − w)`, ρ = 0.12. w = 0 in every band → the
  pre-v2 path bit for bit. (Unchanged from Stage 1.)
- **Kept path**: `gain/(2B)·e^{−jωd}·x` as a 2B-frame spectrum added to the DF EQ stage's output spectrum before its inverse FFT
  (`SharedFir2::process_from_acc_with`): no extra FFT, 0 added latency; d = the LF split's direct-branch delay. (Unchanged.)
- **Modes**: `UpmixParams::mode` auto (default) | relocate (pre-v2, bit-identical) | passthrough; `hrtfctl render --upmix-mode`.
- **Measured** (Stage 1.1; evidence/upmix-v2-stage1.1/, gate B = 64/128/256 vs relocate): classes 1-6 no regression outside the
  D-036 matrix items (class 1 cp_lin 0.0; class 3 lateral 0.0, FB 0; class 5 = relocate; class 6 17.9 → 16.8). Classifier
  scenarios (kept share, `tests/upmix_v2_review.rs`, `evidence/upmix-v2-stage1.1/kept_share_gate.txt`): binaural bursts after
  silence / after a pan relocated ≤ 1.8 %; binaural + own reverb kept ≥ 0.84 down to DRR 0 dB (B=64; 0.95 / 1.00 at 128 / 256);
  band-disjoint mixtures: pan bands 0, binaural bands 1; steps of w > 0.2 outside onsets: 0. Class 7 location-metric items are
  informative: with own reverb or band-limited sources even bypass scores 45-125°, and Stage 1.1 equals bypass there.
  Stage 1.2 (evidence/upmix-v2-stage1.2/, B = 64/128/256): cp_lin footsteps az 80..90 over an uncorrelated pink bed −10..−30 dB
  kept ≤ 0.044 of their energy (was up to 0.83), ≤ 6 flips / 2 s (was ~80); lateral binaural footsteps az 60/80/90 over beds
  −20/−30 dB kept ≥ 0.92 (DF-equalised source; harness raw-HRIR source ≥ 0.91 incl. −10 dB), within 0.01 of Stage 1.1; pan bed
  after louder binaural events kept 0.14/0.21/0.25 (reviewer scenario, was 0.24/0.33/0.34). `tests/upmix_v2_stage12.rs`.
- **Known limits / open**:
  1. Median-plane binaural (L == R with the symmetric KEMAR set) stays relocated to the front (D-036).
  2. Matrix / anti-phase content passes through (D-036, informative gate items).
  3. Mixtures: a band holding a pan AND a time-offset source stays relocated (mixture veto); binaural with a small ITD (phase
     near 0) plus a bed can read as a mixture and be relocated (near the front, small error). Stage 3.
  4. B = 64: frames (128 samples) are much shorter than the 821-tap HRIR, so one binaural source's per-frame coherence above
     5 kHz drops to ~0.6, inside the mixture veto: e.g. binaural 135° band 5-9 kHz relocated at B = 64 only.
  5. Weak direct sound: binaural + uncorrelated bed kept 0.2 at DRR −5 dB, 0 at −10 (own reverb: 0.36 / 0.22 at B=128).
  6. Uncorrelated content starting from silence is kept at its start (onset rule; D-071, numbers corrected by D-083): 29/17/11
     blocks = 39/45/59 ms at B = 64/128/256, then wrapped as before; only with ambience ≥ −6 dB re the source (−12 dB: never);
     gaps under ~150 ms do not retrigger (100 ms measured).
  7. Haas delays longer than the 2B frame (10 ms at B ≤ 256) read as uncorrelated → wrapped ±110° as pre-v2 (D-073).
  8. Footsteps over an equal-level uncorrelated bed: the bed is passed through during each step and wrapped between steps
     (w switches at the step onsets, slews back over 30 ms); the Stage 2 ambience `keep` policy would remove this.
  9. Pan + panned early reflection (a delayed copy at another pan position) is a coherent time-offset (comb) mixture: kept or
     relocated depending on delay, level and B (pan 0 + 1 ms reflection az +80 −3 dB: keep 0/0/0.31 at B = 64/128/256; 0.5 ms:
     0.46/0.65/0.63; pan 30 + 1 ms az −80: 0.45/1/1). Both outcomes are bounded (kept = the original cues; relocated = the
     pan's own position); no cheap consistent rule (D-082).
  10. D-081 trade-offs: a binaural source's decaying tail below a louder continuing pan is relocated with the pan (binaural 90
     steps over pan 30 at −10 dB: binaural kept 0.82/0.89/0.95 vs 0.85/0.96/0.97); binaural pure tones / sweeps whose interaural
     phase passes through 0 read as real (sweep binaural 60: kept 0.62-0.66 vs 0.64-0.68).
  11. Binaural footsteps over a bed only −10 dB down (DF-equalised source): per-band DRR ≈ 0, limit 5 applies (kept 0.18-0.77,
     unchanged by Stage 1.2 within 0.01).
  12. Kept output "about 0.3 dB quieter" than the original (owner, `bin_az+60_el+0`, 2026-11-03; D-113): NOT a level error.
     Two-ear power of the auto / passthrough render vs the original is 0.000 dB (B = 64/128/256, 44.1 and 48 kHz, per ear
     ≤ 0.001 dB, every band 20 Hz-20 kHz within 0.03 dB). The kept output is exactly the original through the LR4 split's
     2nd-order allpass (LP + HP at 250 Hz, D-019) delayed by the LF delay (5 samples at 44.1 kHz): residual −137 dB re
     signal. The allpass rotates the phase of the content around 250 Hz, which changes the waveform's crest factor: sample
     peak −0.71 / −1.05 dB (left/right ear) on this item. A peak-reading meter or peak-normalised comparison shows that as
     "quieter"; the power (what D-016 specifies) is unchanged. No fix (the allpass is what makes the LF split notch-free).

## 8. Synthesis `bin` vs `bank` (D-140, 2026-11-08)
- `bin` (default): per-bin gains on the 2B overlap-save frame spectrum (§7, unchanged). Known limit: block-edge crackle on dense
  content, edge/inner d2 3.7-9.6 (music), 1.6-3.0 (100 ms pan flick), from (1) acausal zero-phase per-bin gains applied
  circularly in the frame and (2) the per-block gain switch across all partitions.
- `bank` (opt-in, `[render] upmix_synth = "bank"`): `spatial::BandBank` (causal subtraction tree, 2nd-order Q 0.5 low-passes at
  the estimator band edges, bands sum to the input exactly, zero delay); per band the same gain law (`band_coef`), crossfaded
  sample by sample from the previous block (ramp start = onset share, classifier onset share when a keep weight moved, or 1 on
  the first block); grid / ambience / kept feeds are time signals whose [previous, current] frames are FFT'd into the FDLs
  (`synthesise`). Edge 0.94-1.04; all default-path gates pass on it (tests/bank_*.rs), level DAR worst -0.18 dB.
  Costs: location class 5 31.9/32.2/33.4 -> 35.8/41.2/39.4 deg (B=64/128/256), front/back flips 0.25 -> 0.25-0.42 (the bank's
  non-power-complementary overlaps leak one source into a neighbouring band's rendering when the bands' coefficients differ);
  CPU ~1.85x on dense content. Next: D-142.
