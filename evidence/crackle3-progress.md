# Block-edge crackle, round 3 (production `xfade` synthesis) — 2026-11-09

Status: DONE in the main tree, NOT Opus-reviewed (tier A: `hrtf-core` process paths). Decisions D-200..D-205.
Default changed: `UpmixParams::synth = Xfade` + `junction_match = true`. `bin` (shipped) and `bank` stay selectable.

## What was built
- `spatial.rs`: `UpmixSynth::Xfade` ("xfade"), `XfState`, `ramp_split` (raised-cosine ramp computed exactly from the
  zero-padded block spectrum: no extra FFT; unit test `xfade_ramp_split_is_exact`), `process_xf`, `bin_coef` (the
  `build_feeds` + `split_keep` law per bin), `xf_feeds` (three coefficient sets per bin into the grid / ambience / kept
  frames). `bin` code untouched (bit-identical: pre-v2 and pre-room goldens pass with `synth = Bin`).
- `conv.rs`: `SharedFir2::set_junction_match` (3-sample fade + 64-sample zero-DC lobe), `BlockFft64::last_pre_block`.
- `render.rs`: junction match enabled for stereo + upmix + not passthrough + xfade + `junction_match`.
- `UpmixParams::junction_match` (replaces the prototype's env switches; no env reads remain).
- CLI `--upmix-synth xfade|bin|bank`, `[render] upmix_synth` (pw config, test), `hrtfctl fit` compares the default
  (xfade) with bank, config/hrtf.toml comment.
- Tests (tests/edge.rs): `lowpass_20k` (in-band metric), `xfade_is_default`, `block_edge_gate_default`,
  `junction_match_only_removes_junction_energy`, `xfade_in_band_level_vs_bin`, `xfade_golden_fingerprints`;
  diagnostics `edge_table` (now with xfade with/without JM and the in-band metric), `ultrasonic_table`.
  Level bound `oct 4 kHz` upmix 4.0 -> 4.75 in levels.rs / bank_levels.rs / personal.rs (D-203).
- Not regenerated: tests/bank_upmix_v2.rs (the only change in upmix_v2.rs is the pre-v2 golden, which the bank copy
  replaces by `bank_golden_fingerprints`). Note: the `level_of` helpers in src/levels.rs build their own default
  `RenderConfig`, so the level_of rows of tests/bank_levels.rs exercise the DEFAULT synthesis (now xfade), not bank
  (pre-existing, unchanged).

## Measured (evidence/crackle3/)
| metric (worst over music + flick, auto + relocate, both ears) | bin (shipped) | xfade, no JM | xfade (default) | bank |
|---|---|---|---|---|
| in-band edge/inner d2 (< 20 kHz), B = 64 / 128 / 256 | 2.97 / 2.37 / 2.87 | 2.79 / 1.51 / 1.27 | 1.17 / 1.05 / 1.08 | ~1.0 |
| full-band edge/inner d2 | 8.6 / 7.5 / 9.6 | 8.2 / 4.2 / 3.0 | 2.22 / 1.22 / 1.19 | 1.04 |
| energy > 22.1 kHz re total (music, relocate, L / R) B=64 | -20.0 / -20.8 | -23.2 / -21.9 | -38.5 / -38.5 | -62.1 / -74.7 |
| same, B = 128 / 256 (worst ear) | -25.9 / -29.1 | -30.0 / -33.8 | -44.7 / -46.7 | -62.6 / -62.2 |
| moving-pan weighted spurious (dB), B = 64/128/256 | -54.3 / -49.5 / -43.9 | - | -56.2 / -55.8 / -53.2 | - |
| CPU stereo upmix, independent noise (1 core, host load ~5) | 3.71 / 2.24 / 1.41 % | - | 4.49 / 2.82 / 1.82 % (1.21/1.26/1.29x) | ~1.85x |
| CPU panned single source / keep path | - | - | 1.07-1.15x / 1.07-1.10x | - |
| location (classes 1/2/3/6/7 means) | as shipped | - | identical | class 5 worse |

Upmix off: edge ~1.0; > 22.1 kHz -60 / -76 dB. The 20 kHz (in-band) target 1.15 is met at B = 128 / 256, not at B = 64
(1.17; gate 1.20). The remaining junction energy is D-140 mechanism 1 (acausal per-bin gains, circular in the frame);
removing it needs causal gains (D-142) or time-domain feeds (`bank`).

Level (D-203): 4 kHz octave decorrelated, B = 128: `bin` total -3.42 / -3.64 dB, of which 13 % of the power lies outside
2-8 kHz (spurious); xfade -4.10 / -4.25 with 2 % outside; in band the two agree within 0.1 dB; hard-switch control
-4.03 / -4.19 (the crossfade costs 0.06 dB). Pink -0.03 / -0.05, DAR worst -0.45 (bin -0.33; hard-switch control -0.41).

Junction match (D-202) vs none (xfade): below 8 kHz level change <= 0.008 dB, difference <= -25.9 dB re band (B = 64),
<= -36 / -40 dB at B = 128 / 256; never adds energy above 8 kHz; removes up to 6.7 dB at 16-20 kHz and 16 dB above
20 kHz (B = 64 music, R ear: mostly junction energy, music has little content there).

Location gate (vs /tmp/hlg/crk/loc_ship_*; the new binary with `--upmix-synth bin` reproduces the shipped results
exactly): flags dpl2_az+145 (B = 64, 128), dpl2_az+110 (B = 256): exact ITD cross-correlation ties of kept matrix
content (renders differ by -135.6 dB); mix_bin120_bin-60_amb/binB (B = 128): template-distance tie (0.5 %), ITD
identical, ILD 0.02 dB. D-204; `location_tie_check.py` (paths under /tmp/hlg, rerun after regenerating).

## Tests
`cargo test --release --workspace` (CARGO_TARGET_DIR=/tmp/hlg/c3-target): 246 passed / 0 failed / 30 ignored; clippy
-D warnings and fmt clean.

## Open / next
- Opus review (tier A): `process_xf`, `ramp_split`, `bin_coef`, `xf_feeds`, `SharedFir2` junction match, render wiring.
- B = 64 in-band 1.17 (> 1.15): needs mechanism 1 (D-142 causal gains) or accepting it.
- CPU follow-up: two bin ranges per FDL slot (50-57 % zero bins inside ranges for both syntheses, bit-exact to skip).
- Owner: listen in a game (no ad-hoc A/B per the owner rule; `hrtfctl fit` still offers xfade vs bank).
- Idea not built: band-limit the HRTF path at ~21 kHz for 44.1 kHz HRIR sets (design decision).

## Re-run
`CARGO_TARGET_DIR=/tmp/hlg/c3-target cargo test --release -p hrtf-core --test edge -- --ignored edge_table ultrasonic_table --nocapture`;
CPU: evidence/crackle3/cpu_ab_bench.txt (script: bench --block B --seconds 2 --upmix-synth bin|xfade, 3 interleaved reps);
location: `SYSTEMS=upmix_on tools/location_baseline.sh /tmp/hlg/loc_xf_B <hrtfctl> B`, then `location_eval.py gate`.
