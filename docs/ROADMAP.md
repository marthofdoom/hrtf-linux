# Roadmap
- **M0** DONE 2026-11-02: KEMAR is HDF5 v0, chunked + shuffle/deflate → D-005 closed (one-time converter).
- **M1** `hrtf-core`: SOFA load, partitioned convolution, surround rendering, then stereo upmix prototype (offline via `hrtfctl`). Null tests + benches against PERFORMANCE gates.
  - DONE 2026-11-02 (evidence/m1-2026-11-02.md): HRIR loader + resample-at-load; UPOLS convolution (null -131 dB re peak, 0 allocations,
    0 latency); layouts mono/stereo/5.1/7.1 + LFE; upmix prototype (exact for single panned sources); `hrtfctl render|nulltest|bench`;
    tests incl. click/transient. CPU 7.1@256 = 0.19%.
  - OPEN in M1: listening test (upmix defaults, LFE level D-003, ambience at ±110°); frequency-response measurement for the gate;
    upmix fast-pan staircase (crossfade/slew fix, see DESIGN findings 4); headroom policy; KEMAR licence confirmation.
- **M2-prep (round 2)** DONE 2026-11-02 (evidence/m2prep-2026-11-02.md): DF EQ, rate-independent per-layout calibration,
  level-preserving upmix split, stereo LF direct path, lead trim, NaN/Inf/denormal/reset robustness, 5.1 device config.
  OPEN: fast-pan fix (DESIGN round-2 options), upmix leakage/spurious regression review, listening, KEMAR licence (D-015).
- **Round 3 (review fixes)** DONE 2026-11-02 (evidence/round3-2026-11-02.md, D-030 … D-034): upmix onset rule (click
  leakage -131 dB), clean leakage metric + gate, smoothstep pan + weighted spurious gate, equal-level 5.1/7.1 speakers, EQ
  flatness test, LF delay doc fix. OPEN: onset rule vs D-028 (owner), fast-pan fix (item 8, DESIGN round 3), weak-transient
  leakage (< ~6 dB onsets), narrow-band onset false triggers at B=64, listening, idle-host re-bench.
- **M2** `hrtf-pw`: real-time node, bypass-on-error, xrun soak test. D-004 closed (native node).
  - DONE 2026-11-02 (evidence/m2-progress.md, evidence/m2-2026-11-02.md): bindings spike (D-023); node `hrtf.sink` with layout
    plan, block adapter (D-024), off-thread engine rebuild + mailbox swap + fades, bypass/fault policy (D-026), control socket
    (D-025), config `[node]`; `hrtfctl on|off|toggle|status|bypass` + service template (D-027, unit-tested only);
    `tools/m2_node_test.sh` (isolated): node output bit-exact vs `hrtfctl render` at q = 256/1024 (stereo upmix, 7.1, clicks),
    0 added latency at multiples of B, bypass bit-exact.
  - OPEN: xrun gate (owner system runs PipeWire without RT scheduling and the soak machine was at load ~32/16 cores, see
    PERFORMANCE); live rate-change renegotiation unverified; `hrtfctl on/off` never run live; ProcessLatency not reported to
    PipeWire when the adapter adds latency; listening.
- **Upmix v2 (D-028, TOP PRIORITY)** design `docs/DESIGN-upmix-v2.md`. Stage 1 (classify + passthrough) BUILT 2026-11-03
  (D-035/D-036, `evidence/upmix-v2-stage1-progress.md`): mode auto default; lateral binaural now passes through (gc 0),
  pans unchanged. Stage 1.1 (Opus review findings 1-6) BUILT 2026-11-03 (D-070..D-073, `evidence/upmix-v2-stage1.1-progress.md`):
  quadratic coherent-part classifier, classifier onset rule, mixture veto, binary weight + 30 ms slew; new gate class 7 +
  `tests/upmix_v2_review.rs`. Stage 1.2 (re-review findings 1-4) BUILT 2026-11-03 (D-080..D-083,
  `evidence/upmix-v2-stage1.2-progress.md`): one-channel onset (hard pans over beds relocated), real-frame run (pan bed after
  kept events), docs; `tests/upmix_v2_stage12.rs`. OPEN: Opus review of the Stage 1.2 diff, sign-off on D-071 (cp_lin test
  start-up exemption), D-082 (pan + panned reflection) and D-036 (matrix = bypass, median-plane mono), listening; Stages 2 (ambience keep/wrap: also removes the bed switching under
  binaural footsteps, D-070 limit 8) … 5.
- **M3** Optional: virtual 5.1/7.1 device + WirePlumber per-stream routing, `hrtfctl install/status`.
  - DONE (D-040): per-stream routing = `wireplumber/scripts/hrtf-routing.lua` + `hrtfctl routing print`; verified in an
    isolated PipeWire/WirePlumber instance (see `wireplumber/README.md`). NOT installed in the live session.
  - OPEN: virtual 5.1/7.1 device, `hrtfctl install`; routing needs a WirePlumber restart after edits; with `hrtfctl on`
    (node = default sink) "bypass" streams land on the node too, see D-040.
- **M4** Polish: AVX-512 dispatch, quantum 64, docs, packaging.

- 2026-11-08 crackle (fast-pan / block-edge) fix: opt-in `upmix_synth = "bank"` (D-140; crackle gone, ~1.85x CPU, class-5
  mixtures worse), default `bin` unchanged. NEXT: owner listening A/B bin vs bank; research D-142 (causal min-phase per-bin
  gains + crossfade) or a better bank before `bank` can become the default; Opus review of the bank synthesis (tier A).
