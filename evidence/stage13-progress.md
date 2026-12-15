# Upmix v2 Stage 1.3 (game stereo with its own reverb / ERs, D-115) — progress log, 2026-11-08/09

Brief: Stage 1.2 review open items (D-084 2-4): (1) hard pan + stereo reverb / ERs kept (bypass-like), (2) partial-w comb
cells and flips, (3) Re C / fim sums over DC and < 300 Hz bins. Opus-authored (tier A): `crates/hrtf-core/src/spatial.rs`
(`one_channel`, `classify`, new `mute_window`, `inphase_residual`), `crates/hrtf-core/tests/upmix_v2_stage13.rs`.
Pre-change tree copy + binary: session scratchpad `pre13/`, `hrtfctl.pre13`. Evidence: `evidence/stage13/`.

## DONE
- (1) D-180 raw mute: (a) frame-mute run (300-1000 Hz classifier bins, onset block >= 18 dB, then >= 14 dB, confirmed after
  5 ms span; holds), (b) time-domain 3 ms low-band window (800 Hz LP, >= 18 dB, no hold, B-independent). Both measure the
  quiet channel minus its in-phase copy of the loud one. D-181: decaying tail counts as older content in D-080 (only when it
  fell > 10 dB; such runs need the 5 ms span). D-182 (item 3): frame sums over classifier bins only.
- (2) D-183: partial-w / flips measured; after (1) the pan + reverb toggling is gone (48-64 flips -> 0, 6.6-9.1 % partial
  -> 0). Per-block slew step 0.18 tried and REJECTED (B = 64 binaural over bed 0.92 -> 0.82, 8 flips). Released holds
  switch at their onset's share; confirmed pans in one block.
- Tests: tests/upmix_v2_stage13.rs gated `hard_pan_over_reverb_b{64,128,256}` (<= 0.1 outside D-185 limits; worst gated
  0.100 / 0.039 / 0.019), `binaural_with_reverb_kept` (>= 0.9 at DRR +12, shots also +6 and B >= 128 at 0), 
  `music_with_fx_partial_and_flips` (<= 3 % partial: max 0.5 %); ignored probes `probe_*` (grids, traces, KEMAR ILD,
  binaural worst cases). Stage 1.1/1.2 review tests and all other hrtf-core tests green unchanged; hrtf-cli 83, hrtf-pw lib
  32 green; fmt, clippy -D warnings clean (one lint allowed in the probe test file).
- Gates: location B=64/128/256 vs pre13: 0 failures, class means identical (evidence/stage13/location_*). Relocate golden
  bit-identical; auto goldens (room.rs, bank fingerprints) unchanged; bank copies not regenerated (no original changed),
  green. Edge probe identical (auto 2.95/2.65/3.04). Levels (D-016) tests green. Alloc 0, latency 0.
- CPU (interleaved A/B, evidence/stage13/cpu_ab_*): upmix rows 1.03-1.06x, controls 0.98-1.05; ≈ 2.2/1.23/0.83 % quiet.
- Docs: DESIGN-upmix-v2 §7 (Stage 1.3 paragraph, measured, limits 13-18), DECISIONS D-180..D-185, PERFORMANCE, ROADMAP.

## Results (kept share of the pan's / binaural source's energy; grid = laws cp/lin/x3d x az 45/60/75/90, pre-delay 0/1/2/5 ms,
## DRR +12/+6/0/-6 dB, beds -40/-25/-10 dB; evidence/stage13/grid_summary.txt, probe_grid_*.txt)
| scenario (hard pans, ILD >= 18 dB) | B=64 before -> after | B=128 | B=256 |
|---|---|---|---|
| gunshot + diffuse reverb, grid mean | 0.33 -> 0.006 | 0.53 -> 0.016 | 0.76 -> 0.11 |
| gunshot, DRR -6 (max) | 0.36 -> 0.02 (0.14) | 0.54 -> 0.05 (0.27) | 0.71 -> 0.39 (0.54) |
| footsteps + diffuse reverb, mean | 0.19 -> 0.006 | 0.31 -> 0.026 | 0.43 -> 0.06 |
| footsteps/shots, same-position ERs + tail, mean | 0.15-0.20 -> <= 0.002 | 0.26-0.37 -> <= 0.020 | 0.39-0.58 -> <= 0.006 |
| speech-like (smooth onsets) + reverb, mean | 0.03 -> 0.03 | 0.14 -> 0.14 | 0.35 -> 0.35 (limit 17) |
| binaural shots az 60/90/120/-90 + reverb, worst drop | 0.07 (DRR -6) | 0.02 | 0.00 |
| binaural footsteps + reverb, worst drop | 0.08 (DRR -6) | 0.01 | 0.01 |
| shot x3d90 + reverb: flips / partial | 48 / 8.9 % -> 0 / 0 | 64 / 8.0 % -> 0 / 0 | 62 / 6.6 % -> 0 / 0 |
| binaural shot 120 + reverb: flips / partial | 40 / 5.9 % (same) | 56 / 6.5 % (same) | 56 / 7.7 % (same) |

## DONE (r14, Opus review fixes, D-186)
- Verdict reset on new window (+ end-level re-trigger reference), raw >= 6 dB + capped in-phase removal, frame-range share
  10 %, window gate 18 -> 20 dB (binaural window worst 16.2 / 12.6 / 18.7 dB at B = 64/128/256), narrowband probe 0 false
  mutes; new tests centred_bass_with_lateral_binaural_hf_kept, narrowband_binaural_never_muted, kemar_worst_directions_margins;
  real gates in music / binaural tests. Cost: DRR -6 without pre-delay (B <= 128) and early reverb at B = 256 back in limits.
  Location gate 0 failures; CPU 1.02-1.04x; workspace 232 / 0.

## NOT DONE / OPEN
- Opus review of the Stage 1.3 diff (spatial.rs: `mute_window`, `inphase_residual`, `one_channel`, classify broadband
  block, hold release; tests). Sign-off D-185: cells that miss the brief's <= 0.1 (bed -10 + reverb at B >= 128; B = 256
  wet / reverb inside the frame; speech-like smooth onsets + reverb, unchanged). Listening (owner): LoreRim / LAD gunshots.
- Not tried (out of scope / no separating statistic): a steady-state rule for smooth onsets; bank copy of stage13 tests.
