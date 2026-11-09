# Upmix v2 Stage 1 (classify + passthrough) — progress log, 2026-11-03

Brief: implement docs/DESIGN-upmix-v2.md §6 Stage 1 (Opus-authored, tier A). Scratch: session scratchpad.

- DONE: read design §3/4/6, baseline summary, spatial.rs, render.rs, conv.rs SharedFir2.
- DONE: finding: MIT KEMAR normal-pinna set is exactly L/R symmetric, so every median-plane binaural item
  (az 0/180, any el) is L == R bit-exact: indistinguishable from a centre amplitude pan. Stage 1 cannot pass them
  through without breaking cp_lin az 0 (same signal class). Reported, not worked around.
- DONE: spatial.rs classifier (per-bin smoothed Im(L·R*), non-real coherence ν + purity q, 2.5 kHz min
  classification bandwidth, upward evidence coupling, backlash hysteresis) + keep path; render.rs/conv.rs join
  after DF EQ (SharedFir2::process_from_acc_with); CLI --upmix-mode. Calibrator::keep_gain.
- DONE: classifier hardening: coherence-aware noise floor + N_eff hold (bursts / start-up), split law rho = 0.12
  (partial-split level), 2.5 kHz min classification bandwidth. Thresholds tuned on synthetic stress signals
  (diffuse, diffuse bursts, pan+ambience DAR 0, white/pink binaural) and the gate items.
- DONE: location gate B=128 / B=64 (scratch loc6, loc6_64): only matrix items fail (= bypass, by design, D-036).
- DONE: tests: new tests/upmix_v2.rs (6), render::tests::partial_split_level_probe, alloc.rs keep path; all suites green,
  clippy -D warnings, fmt. hrtf-pw compiles unchanged.
- DONE: relocate bit-identity: golden fingerprints (pre-v2 tree) + CLI cmp 104/104 items vs pre-v2 hrtfctl.
- DONE: CPU A/B (loaded host) new/old 1.00-1.02; docs (DESIGN-upmix-v2 §7, DECISIONS D-035/D-036, ROADMAP, PERFORMANCE).
- NOT STARTED: Opus review, listening, Stage 2+.
