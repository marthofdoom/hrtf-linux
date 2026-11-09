# Block-edge crackle fix (adaptive stereo upmix) — progress (2026-11-08: DONE as option A, opt-in)

## DONE (option A, D-140..D-142)
- `UpmixParams::synth` / `UpmixSynth::{Bin, Bank}`; `[render] upmix_synth` (hrtf-pw, validated, loud error, in node status);
  `hrtfctl render|bench --upmix-synth bin|bank`; config/hrtf.toml comment; `tools/edge_probe.py --synth bin|bank`.
- Default `bin` = shipped path bit-identical (all goldens unchanged; location gate default vs shipped B=128: 0 failures).
- `bank` = parked synthesis (one band per estimator band at the estimator band edges, Q 0.5, no env hooks), state only allocated
  when selected (`SynState`).
- Tests: tests/edge.rs `block_edge_gate` (bank, music + flick, edge + straddle, both ears, auto + relocate, B=64/128/256, <= 1.15:
  worst 1.042); tests/bank_*.rs generated copies of upmix, upmix_v2 (+ bank goldens), upmix_v2_review, upmix_v2_stage12, levels,
  robust, alloc: all green with the original gates. Regenerate copies: the python snippet below.
- Bank location (auto): class 1 8.7, class 3 21.6 (= bin), class 5 35.8/41.2/39.4 (bin 31.9/32.2/33.4), FB 0.25/0.42/0.33,
  class 6 17.5/17.3/17.3 (bin 16.8/16.8/16.5). CPU see PERFORMANCE.md (~1.85x dense). Docs: DESIGN-upmix-v2 §8, PERFORMANCE,
  USING (A/B note), ROADMAP, DECISIONS D-140..D-142.

## NOT DONE
- Opus review of the bank synthesis (spatial.rs `BandBank`, `SynState`, `band_coef`, `synthesise`) and plumbing.
- Owner listening A/B bin vs bank in a game; research D-142.

Regenerate tests/bank_*.rs (from crates/hrtf-core/tests): for each SRC in upmix upmix_v2 upmix_v2_review upmix_v2_stage12
levels robust alloc: copy SRC.rs, regex `(?<![:\w])RenderConfig::new\(` -> `bank_cfg(`, `(?<![:\w])cfg_nosplit\(` ->
`bank_nosplit(`, append the bank_cfg / bank_nosplit helpers (see any bank_*.rs tail), header + `#![allow(unused_imports)]`;
in bank_upmix_v2.rs replace the pre-v2 relocate golden test by `bank_golden_fingerprints`. (upmix_v2.rs's
`keep_params_validated` keeps `synth: c.upmix_params.synth` when it swaps in a bad `UpmixParams`, so the copy exercises bank; keep it.)

## Root cause (shipped path; diagnosis table below)
1. Per-bin gains = zero-phase (ACAUSAL) filters applied circularly in the 2B OLS frame -> block-periodic even with frozen
   gains (frozen 2.2-6.0). 2. Per-block gain switch hits every partition at the output block edge (flat time-varying
   3.0-8.7). Flat+frozen ~1.0. At zero latency only causal gain filters can fix 1.

| config (edge/inner d2, L/R) | B=64 | B=128 | B=256 |
|---|---|---|---|
| relocate shipped | 5.34 / 8.58 | 4.25 / 7.47 | 4.92 / 9.61 |
| auto shipped | 5.25 / 8.57 | 3.71 / 6.86 | 3.95 / 8.31 |
| relocate frozen estimates | 5.08 / 6.04 | 2.69 / 4.15 | 2.32 / 2.23 |
| relocate flat gains, time-varying | 3.01 / 4.64 | 3.94 / 6.38 | 5.09 / 8.72 |
| flat AND frozen | 0.97 / 1.01 | 0.95 / 0.98 | 1.14 / 1.30 |
| upmix off | 0.99 / 1.00 | 0.96 / 1.03 | 0.89 / 1.02 |

Fast-pan flick (L->R in 100 ms), shipped: edge 1.59-1.65 / 1.96-1.98 / 2.82-2.97 at B=64/128/256 (upmix off ~1.0).

## D-140 candidate (time-domain synthesis) — results
Causal identity-summing IIR subtraction-tree bank; per-band coefficients (same law as the per-bin code); per-sample linear
crossfade from the previous block (jump at onsets / first block); each grid/ambience/kept feed a true signal FFT'd into its
FDL; analysis unchanged; passthrough unchanged.
| gate | result |
|---|---|
| edge (in-repo, music + flick, edge + straddle, both ears, auto+relocate, B=64/128/256) | PASS, worst 1.042 (gate 1.15) |
| tools/edge_probe.py | PASS 1.00-1.02 (shipped 2.65-3.14) |
| all hrtf-core tests (click -75 dB, pre-echo -115, clean leakage -100, moving pan, separation, upmix_v2*, robust, null, alloc, latency, levels) | PASS, no gate touched; only the relocate/auto golden fingerprints change (expected) |
| level DAR sweep / pink (D-016) | PASS -0.26 dB / +0.04 (2 or 4 bands per estimator band: +0.75 / +1.77 FAIL) |
| location class 1 / 3 | unchanged (8.7 / 21.6, lateral binaural identical) |
| location class 6 | 16.8 -> 17.2-17.4 (auto), relocate 23.6 -> 25.7 at B=64: slightly worse |
| **location class 5 (mixtures)** | **FAIL: 32.2 -> 36.4/41.2/40.4 at B=64/128/256 (auto); FB 0.25 -> 0.33-0.42; mix_pan45_bin150 pan gc 5 -> 62 (heard at rear), mix_bin120_bin-60 binB 5 -> 53 + FB** |
| **CPU (hrtfctl bench, interleaved x3, medians, host load ~4.4)** | **independent-noise upmix 1.83-1.87x (B=64 3.66 -> 6.76 %, 128 2.15 -> 3.94 %, 256 1.34 -> 2.51 %); panned single source 1.05-1.11x; time-offset 1.31-1.37x. B=64 over the 3 % budget even scaled to quiet-machine figures (~3.7 %)** |

Class-5 diagnosis (B=128 auto, mean gc): shipped 32.2; shipped path with per-band CONSTANT gains (no per-bin interpolation)
32.2 => not frequency resolution. Bank variants: 2nd order Q 0.5 41.2, Q 0.3 38.7, 4th order 46.0, 2 bands/estimator band
40.5, 1st order (power-complementary) 34.1 (pan45 fixed, binB still 30 + FB). => the cause is the bank's overlap: a causal
identity-summing split is not power-complementary, so neighbouring bands carry large opposite-phase parts that cancel only
when both bands get the same coefficients. In a mixture they differ (pan band vs kept/ambient band), the cancellation
fails, and one source leaks into the other band's rendering (pan to the ±110 ambience / kept path). Steeper = worse.
CPU: every active grid feed is now a full-range spectrum (was a sparse bin range) + 1 FFT per active feed.

## Options considered (A chosen, D-140)
A. Ship D-140 as an opt-in (`upmix_synth = "bank"`, default stays per-bin): crackle gone where chosen, class-5 and CPU
   costs as above. Cheap: re-add the old build_feeds/split_keep next to the new synth (both in the parked file's history).
B. Hybrid: the per-bin FFT path, plus only mechanism 2 fixed (crossfade old/new gains = 2x upmix MAC, or option (a)).
   Fixes the time step (flat time-varying 3-9 -> ~1), leaves the frozen-gain aliasing (2.2-6): does not reach 1.15.
C. Reduce the aliasing in the FFT path by constraining gain smoothness across bins (fewer/smoother band transitions,
   coupling): partial, trades band-disjoint separation (D-028).
D. Fix the bank: find a split with sharper skirts AND less cancellation (e.g. 1st-order tree with more bands, or a
   designed causal FIR bank applied by fixed OLS = 2K extra FFTs) and cut CPU (sparse feeds by band skirt range is NOT
   allowed: masking bins re-creates aliasing). Research-level; no guarantee for class 5.
E. Accept a small latency (linear-phase gain filters, ~B/4-B/2): violates the latency non-negotiable; listed only for completeness.

## Resume commands
- Re-apply candidate: `cp evidence/edge-fix-wip/spatial.rs.synth crates/hrtf-core/src/spatial.rs`; new goldens: relocate
  64/128/256 = 0x94a4243595e96f21 / 0x2ac0f3493baf17e6 / 0xc90354762743c225 for the Q0.5 bark-band variant (REGENERATE for the
  parked edge-aligned variant), un-ignore `block_edge_gate`.
- `CARGO_TARGET_DIR=/tmp/hel-target cargo test --release -p hrtf-core --test edge -- --ignored --nocapture`
- `python3 tools/edge_probe.py --hrtfctl <bin> --max-ratio 1.15`
- Location A/B: `SYSTEMS=upmix_on tools/location_baseline.sh /tmp/hlg/<tag> <bin> <B>` then
  `python3 tools/location_eval.py gate --baseline /tmp/hlg/old.../results/upmix_on.json --candidate .../upmix_on.json`
