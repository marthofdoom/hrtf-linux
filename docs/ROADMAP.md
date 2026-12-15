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
  kept events), docs; `tests/upmix_v2_stage12.rs`. Stage 1.3 (game stereo with its own reverb / ERs, D-115) BUILT
  2026-11-08 (D-180..D-185, `evidence/stage13-progress.md`): raw-mute rule (frame run + 3 ms time-domain window), decaying-
  tail older content, frame sums over classifier bins; `tests/upmix_v2_stage13.rs`; OPEN: Opus review of the Stage 1.3 diff,
  sign-off D-185 (cells outside the <= 0.1 gate), listening. Stage 1.4 (speech / dialogue) BUILT 2026-11-09 (D-195..D-197,
  `evidence/speech-progress.md`): slow raw mute (hard-panned voices with their own reverb relocated), OPT-IN since the Opus
  review found a D-028 regression (D-198: concurrent same-side binaural sound relocated); default = Stage 1.3; `tests/upmix_v2_speech.rs`;
  OPEN: a concurrency detector before it can be default, re-review of D-198; binaural voices + reverb at DRR 0 and near-median
  binaural relocated (DESIGN §7 limit 20). OPEN (earlier): Opus review of the Stage 1.2 diff, sign-off on D-071 (cp_lin test
  start-up exemption), D-082 (pan + panned reflection) and D-036 (matrix = bypass, median-plane mono), listening; Stages 2 (ambience keep/wrap: also removes the bed switching under
  binaural footsteps, D-070 limit 8) … 5.
- **M3** Optional: virtual 5.1/7.1 device + WirePlumber per-stream routing, `hrtfctl install/status`.
  - DONE (D-040): per-stream routing = `wireplumber/scripts/hrtf-routing.lua` + `hrtfctl routing print`; verified in an
    isolated PipeWire/WirePlumber instance (see `wireplumber/README.md`). NOT installed in the live session.
  - OPEN: virtual 5.1/7.1 device, `hrtfctl install`; routing needs a WirePlumber restart after edits; with `hrtfctl on`
    (node = default sink) "bypass" streams land on the node too, see D-040.
- **M4** Polish: AVX-512 dispatch, quantum 64, docs, packaging.

- 2026-12-14 pan image law (D-240..D-243): mild pans stay near the centre (`pan_center = 0.5`; 1.0 = old law). Open: Opus
  review; class-5 front/back flips of two simultaneous pans (D-241 a); centre sound dragged by a panned / LF-heavy bed (D-243);
  `hrtfctl fit` aspect for `pan_center`; owner listening in game.
- 2026-11-09 crackle round 3: new DEFAULT `upmix_synth = "xfade"` (D-200..D-205; in-band edge 1.17/1.05/1.08, location as
  bin, 1.21-1.29x CPU). NEXT: Opus review (tier A); B=64 residue / mechanism 1 (D-142); two-range FDL slots (CPU).
- 2026-11-08 crackle (fast-pan / block-edge) fix: opt-in `upmix_synth = "bank"` (D-140; crackle gone, ~1.85x CPU, class-5
  mixtures worse), default `bin` unchanged. NEXT: owner listening A/B bin vs bank; research D-142 (causal min-phase per-bin
  gains + crossfade) or a better bank before `bank` can become the default; Opus review of the bank synthesis (tier A).
- 2026-11-12 tray icon (D-210..D-213): crate `hrtf-tray` + installer/release changes done; unit-tested logic, headless run against a fake
  StatusNotifierWatcher on a private bus. NEXT: Opus review; owner checks it live in Plasma (icons, menu, Enable/Disable, notification).

## Owner direction (2026-12-14), not started
- **Goal:** spatial audio convincing enough that a user turns their head or lifts the headset; beyond Windows Sonic / Atmos.
- **Head tracking** from a webcam: OPTIONAL feature, off by default.
- **True spatial source:** custom GE-Proton carrying our Wine spatial-audio patch (docs/SPATIAL-SOURCE.md, route B), changes submitted upstream. Wine is LGPL: keep the patch in a separate fork, not in this MIT repo. Check upstream contribution rules before submitting; owner approves each submission.
- **Third-person listener oddness:** games bake the listener position/blend into what they send; 5.1+/objects do not undo it. Needs per-game investigation.
