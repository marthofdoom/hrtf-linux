# Decisions
- D-001 (2026-11-02) Language: Rust (matches owner's toolchain; real-time safe with discipline). License MIT.
- D-002 (2026-11-02) HRTF: MIT KEMAR normal pinna (generic, permissive); per-user HRTF out of scope. Owner: generic is good enough. KEMAR is only the default dataset; the loader takes any SOFA, so it can be swapped for another generic set.
- D-008 (2026-11-02) Headphone-agnostic: no headphone-specific EQ/compensation, no per-user HRTF. Owner swaps headphones often (currently HiFiMAN Sundara; not a tuning target). Output is plain binaural stereo.
- D-003 (2026-11-02) LFE: default mix to both ears (low-passed), configurable. Revisit by listening test.
- D-005 (CLOSED 2026-11-02) SOFA reading: **one-time converter**, not an in-tree HDF5 reader, not libmysofa FFI.
  `tools/sofa2hrir.py` (h5py + numpy) converts any `SimpleFreeFieldHRIR`/`FIR` SOFA into `.hrir`, a trivial documented
  little-endian file (format in `crates/hrtf-core/src/sofa.rs` and the script docstring); the Rust loader is ~100 lines with no
  dependencies. The SOFA original stays in `data/hrtf/`; the converted `MIT_KEMAR_normal_pinna.hrir` (5.8 MB, f64, bit-identical
  to the SOFA arrays) is checked in so building/testing needs no Python.
  Why: the KEMAR file is HDF5 superblock v0 with *chunked* datasets (B-tree v1 index) filtered with *shuffle + deflate*, plus
  netCDF-4 dimension-scale references. A correct in-tree reader needs superblock/object-header/symbol-table/B-tree/heap parsing
  plus a filter pipeline and a deflate crate, for one file layout; other SOFA writers (newer netCDF/HDF5, libver latest) use
  superblock v2/v3, fractal heaps and link messages, so "any SOFA loadable" would grow it further. libmysofa FFI adds a C build
  dependency for something done once offline. Converter rejects (loudly) non-integer or negative `Data.Delay`, R != 2, mixed rates.
  Integer delays are applied as leading zeros, so ITD stays in the IRs. Cost: converting a new SOFA needs `pip install h5py` in a venv.
- D-009 (2026-11-02) Latency accounting: uniformly partitioned overlap-save with B = host quantum has **0 samples algorithmic latency**
  (block k's output contains the response to block k's input; tested exactly in `tests/latency.rs`). The only latency is the host's
  own quantum buffering. A host quantum != B would add a B-sample FIFO (M2 concern).
- D-010 (2026-11-02) Upmix architecture (M1 prototype): per-band PCA of the smoothed 2x2 covariance on the convolution's own
  `2B` spectra; direct part panned between the two bracketing virtual sources of a fixed 5° grid (native KEMAR horizontal
  resolution, nearest measurement, no HRIR interpolation), ambience to ±110°. Gains are applied once when a spectrum enters a
  grid source's FDL; HRIR partitions are never modified. Defaults 8 bands, band coupling 0.5 (measured: 20 bands roughly doubles
  click pre-echo for no separation gain; coupling >= 0.75 loses a second, band-disjoint source). Evidence: `evidence/m1-2026-11-02.md`.
- D-011 (2026-11-02) LFE path (implements D-003): causal 4th-order Butterworth low-pass (two f64 biquads, 120 Hz) added equally to
  both ears at -6 dB per ear by default. Time domain: zero latency, no extra FFT partitions. Level still to be confirmed by listening.
- D-012 (2026-11-02) HRIR normalisation: one scalar for the whole set so the frontal (0°,0°) pair has mean ear energy 1. No limiter,
  no dither (D-007), so hot inputs can exceed 0 dBFS at the output (7 channels of -6 dBFS noise → +9 dBFS). `hrtfctl render` warns
  loudly; headroom policy for the real-time node is an open M2 question.
- D-013 (2026-11-02) Null-test gate is read as "residual < -120 dB relative to the reference output peak" (= dBFS residual of a
  0 dBFS-peak output). An absolute dBFS gate cannot hold for outputs above full scale in f32 (sample rounding alone is about -124 dBFS at +14 dBFS).
- D-014 (2026-11-02) 5.1 surround channels are placed at ±110° (ITU-R BS.775, which 5.1 game panners target); 7.1 side ±90°, back ±150°.
- D-006 (2026-11-02) Priority: upmix + HRTF is the main feature; virtual surround device is optional, must not compromise it.
- D-007 (2026-11-02) Quality bar: no HRIR truncation, no in-path resampling, null-tested.
- D-015 (2026-11-02) KEMAR is a DEV dataset only. Its SOFA file says "No license provided, ask the author for permission", so D-002's 'permissive' claim is withdrawn. Owner intends to open-source under MIT: before release, swap in an openly licensed set (or build our own foundation) once the renderer is proven. Keep the loader dataset-agnostic; do not commit/publish KEMAR files in a public repo.
- D-016 (2026-11-02) Level neutrality (owner): NO limiter, gate, soft-clip or headroom trim anywhere in the path; output must not be quieter or louder than the input. Normalise the HRIR set so a reference signal's power through the renderer matches the plain downmix of the input, per layout; internal f32 may exceed 0 dBFS exactly as the unprocessed stream would. Supersedes the 'headroom policy' question from the M1 report. Implementation pending (after review).
- D-004 (CLOSED 2026-11-02) Host = native PipeWire node (Rust bindings), not LV2-in-filter-chain. Reasons: runtime bypass switch for instant A/B, core owns block-size/format adaptation, node can report faults. Owner installs libpipewire dev headers. CLI contract: `hrtfctl on|off|toggle|status` (on = start user service, set its sink default, remember previous default; off = stop, restore previous default); runtime bypass without tearing down the graph.
- D-017 (2026-11-02) Diffuse-field EQ (implements owner-approved H1): one minimum-phase filter from the solid-angle-weighted (sampled spherical Voronoi) both-ear average |H|², 1/3-oct Hann smoothing in dB, LF loudspeaker roll-off inverted with a soft 24 dB cap re the 200-400 Hz plateau (CLOSED, owner 2026-11-02: 24 dB, raised from 20 dB so the response is flat down to 20 Hz; KEMAR diffuse after EQ: -0.42 dB at 20 Hz, -0.34 at 31.5, -0.24 at 40, -0.15 at 50, all within 0.5 dB; at 20 dB it was -3.3/-1.3/-0.25 at 20/40/50 Hz), held outside 20 Hz-20 kHz, FIR cut at -100 dB tail (9175 taps @48 kHz, 191 ms; was 5784 taps with the 20 dB cap, i.e. 1.59x; EQ partitions 72 at B=128, was 46; CPU in docs/PERFORMANCE.md). Applied ONCE per ear on the summed HRTF output (`conv::SharedFir2`): LTI-identical to convolving every IR, but 2 convolutions instead of up to 39. `crates/hrtf-core/src/eq.rs`.
- D-018 (2026-11-02) Level calibration (implements D-016, H3, item 3): per-source scalar folded into the HRIR partitions; target = plain-playback (downmix) total two-ear power of that channel for decorrelated pink 20 Hz-20 kHz, computed spectrally (rate-independent) through the real EQ FIR and, for stereo, the coherent sum with the LF direct branch (quadratic in g, `render::Calibrator`). Upmix grid sources calibrated on a coherent panned reference, ambience sources on an uncorrelated one. Supersedes D-012 (frontal-energy normalisation). Residuals: white/octaves/tones deviate by the HRTF's own direction-dependent spectrum (evidence/m2prep-2026-11-02.md); coherent centre content through the ±30° pair +0.3..+1.4 dB at 160-500 Hz, phantom-centre comb above.
- D-019 (2026-11-02) Stereo LF direct path (M1): Linkwitz-Riley 4 split at 250 Hz (LP and HP in phase at all f: no notch), below it L->left ear and R->right ear at unity; delay searched at setup (4 samples for KEMAR at 48 kHz with the 24 dB EQ cap, D-034). 250 not 200 Hz: anti-phase 125 Hz octave -0.70 dB at 250, -1.5 dB at 200. IIR in the time domain, not a per-bin blend: a 2B frame resolves 375 Hz bins at B=64. Not applied to 5.1/7.1 (stays an exact HRTF convolution; LFE already bypasses the HRTF; discrete game mixes rarely carry anti-phase bass; coherent bass across 5 mains is ~+2 dB vs BS.775 — physics, reported) nor mono (no pair summation).
- D-020 (2026-11-02) Common-lead trim (L6): -60 dB measured re the LOUDER ear of each measurement, guard 4: 18 samples @48 kHz = 0.375 ms removed. Per-IR reference (as briefed) gives only 5 samples (1 after guard) because 6 quiet contralateral KEMAR IRs carry 16-bit noise/DC before arrival (-59 dB of their own energy); worst dropped re own IR is -56.7 dB. Flagged for owner review. Latency = host block + trimmed HRIR onset.
- D-021 (2026-11-02) Upmix split law (H2): the reviewer's sqrt(1-w²) (power-complementary) law is level-neutral only when the direct and ambience renderings are incoherent; measured +1.2 dB (hard-left source vs ambience at 110°). Implemented the general law α = (-wC + sqrt(w²C² + (1-w²)A²))/A with pink-weighted cross-powers A, C (reduces to sqrt(1-w²) for C=0, 1-w for C=A); exact Ps+2Pa under the direct+diffuse model. Plus power-normalised grid panning with the neighbours' pink-weighted coherence (flat across bins), α dead-zone below 0.01. Per-bin (frequency-dependent) versions of either were tried and rejected: non-flat per-bin gains alias (moving-sine spurious -36.6 dB, click leakage -22.8 dB at B=64).
- D-022 (2026-11-02) Gate changes (with reasons). Core convolver null gate -120 dB re peak UNCHANGED (passes, -129..-134). New whole-path null (HRIR + EQ) gate -115 dB re peak: measured -119.6/-123.8/-123.3 at B=64/128/256, limited <100 Hz by f32 partition cancellation of the EQ's +31 dB LF correction (the HRTF->EQ hand-over is f64 to avoid a -115 dB white floor). Upmix gates: click error -80 -> -75 dB (measured -78; a smoother remnant now goes to ambience instead of being dropped); click pre-echo and fixed-path pre-click silence -120 -> -115 dB re peak (f32 floor of the cascade, measured <= -119.7); click-over-ambience leakage -30 -> -25 dB (B=64 -27.2 vs M1 -33.7; B=128/256 -37.5/-38.5 vs M1 -50.9/-46.7) — REGRESSION from the level-preserving split, needs review/listening; moving-pan spurious -45 -> -38 dB (measured -42.8/-42.8/-39.3 vs M1 -55.6/-54.5/-48.5; EQ + split law). Block-edge d2 ratio gate (< 1.15) unchanged, now 0.65-0.72.
  CORRECTED (round 3, 2026-11-02; evidence/round3-2026-11-02.md): the causes were NOT the level-preserving split itself.
  Click leakage = per-bin gain variation in the click block (circular aliasing; removed by the onset rule D-030: clean
  metric -131.9/-133.6/-131.5 dB) + the DF EQ re-weighting the aliasing products toward its +31 dB LF / HF-edge
  corrections (rule off, clean metric: EQ on -27.1/-44.8/-47.3 vs EQ off -35.4/-48.8/-52.2 dB). The -25 dB leakage gate
  is superseded by D-031 (-100 dB, clean metric). Moving-pan spurious = the coherence pan normaliser's slope kink at every
  grid crossing (removed by the smoothstep D-032: weighted -44.6 -> -54.3 dB at B=64) + the EQ lift of sub-200 Hz and
  >12 kHz products (flat EQ on -44.8 vs off -53.5 dB at B=64; weighted on/off -54.3/-53.7). The flat -38 dB gate stays,
  a weighted gate is added (D-032).
- D-023 (2026-11-02) PipeWire bindings (M2 STEP 1): `pipewire` 0.10.1 (MIT, feature `v1_0_0`) builds against the installed 1.4.2
  headers (bindgen + clang). rustc here is 1.83, so the lockfile pins `cfg-expr` 0.17.2, `system-deps` 7.0.5 (toml 0.8) and
  `indexmap` 2.6.0 (newer releases need edition 2024 / rustc 1.85); `cargo update` will undo this unless the toolchain is >= 1.85.
  CAN: `Stream` (connect, update_params, dequeue/queue raw buffers, `trigger_process`, `time()` = `pw_stream_get_time_n`, RT-safe),
  `StreamFlags::{RT_PROCESS, TRIGGER, MAP_BUFFERS, AUTOCONNECT}`, `AudioInfoRaw` (build EnumFormat pods, parse Format), main-loop
  timers/signals. The listener trampolines are plain calls into boxed closures (no allocation per callback).
  CANNOT (safe API): `pw_filter` is not wrapped at all; `PW_STREAM_FLAG_ASYNC` is missing from `StreamFlags`
  (used via `from_bits_retain(pw_sys::..._ASYNC)`); buffer data is reached through `pw_sys` raw pointers in the process callback
  (minimal `unsafe`, in `crates/hrtf-pw/src/main.rs` only). No custom node `Props` controls (D-025 uses a socket instead).
  Node shape = PipeWire's own `module-loopback` / filter-chain pattern, NOT `pw_filter`: a capture stream with
  `media.class = Audio/Sink` (the sink clients target; adapter + WirePlumber treat it like any virtual sink) and a playback stream
  `Stream/Output/Audio` (session manager links it to the hardware), same `node.group` + `node.link-group` (same driver; WirePlumber
  never links our output back into our own sink). Playback is connected first with `TRIGGER`; the capture stream (`ASYNC`) only
  calls `trigger_process(playback)`; the playback process dequeues the capture buffer and renders. A `pw_filter` would need manual
  linking of its output ports and no WirePlumber default-sink integration.
  Spike result (evidence/m2-progress.md): stereo passthrough node, pw-cat -> node -> pw-record, Dummy-Driver graph at quantum 1024:
  output BIT-EXACT vs input and 0 samples offset vs the sink's own monitor ports (no added cycle of latency).
- D-024 (2026-11-02) Block policy (M2): core block B = 128 by default (`[node] block`, power of two). Quanta that are multiples
  of B (128/256/512/1024, PipeWire's usual ones) add 0 latency; other quanta go through a preallocated FIFO adding
  P = B - gcd(q, B) samples (minimum for a constant-latency FIFO; q = 64 -> 64 = 1.33 ms, q = 32 -> 96), logged as WARN and
  reported in `status`. Why 128 and not 64: B = 64 costs ~1.7x CPU on the stereo upmix (PERFORMANCE: 1.74 % vs 1.01 %) and the
  upmix worst case exceeds the 3 % budget at 64; the latency penalty only appears for q < 128, which desktop/game streams
  rarely request. OWNER DECISION: if the graph runs at q = 64 (pro-audio/low-latency setups), set `block = 64`.
  Quantum change = FIFO re-prime (drops < B pending samples; nothing between multiples of B). Not auto-adapting B (rebuild
  per quantum) to keep the engine constant; possible M4 item.
- D-025 (2026-11-02) Runtime control = Unix socket `$XDG_RUNTIME_DIR/hrtf-linux/<node.name>.sock`, one request line per
  connection (`ping`, `status` -> flat JSON, `bypass on|off|toggle`, `reset`). Chosen over node `Props` (`pw-cli set-param`):
  the safe bindings have no custom-Props support, Props on an adapter-wrapped stream would need hand-built pods both ways and
  a param-changed parser on the main loop, and `status` needs more than Props can carry (counters, latency, plan).
  The socket thread only stores atomics; the RT thread reads one relaxed bool per cycle. A second node with the same name
  refuses to start (socket answers ping).
- D-026 (2026-11-02) Fault and bypass policy: bypass = plain-playback downmix (D-016 reference; stereo bit-exact passthrough),
  time-aligned with the wet path, core kept running (warm) while bypassed, linear crossfade `fade_ms` (10 ms) on toggles and on
  engine swaps (new engines start dry). Fatal = core `internal` or `malformed` counter > 0 -> bypass latched until `reset` /
  format change, ERROR log. Non-finite input and overflow stay core-handled (zeroed + counted + WARN), not fatal: bypassing
  would hand them to the device. Missing engine for the current format -> first-two-channel passthrough, counted
  (`transitional`). Over-size quantum -> mute, counted. Nothing is silent without a counter and a log line.
- D-027 (2026-11-02) `hrtfctl on|off|toggle|status|bypass` (D-004 contract): default sink read/written through
  `pw-metadata 0 default.configured.audio.sink` (JSON `{ "name": ... }`, name based, no wpctl id lookup); previous default kept
  in `$XDG_STATE_HOME/hrtf-linux/state.json` (written before the service starts, never overwritten by "unknown"); `on` =
  record previous -> `systemctl --user start hrtf-linux.service` -> wait for socket `ping` (5 s) -> set default; `off` =
  restore previous (or clear the key, WARN) only if the default is still ours -> stop -> forget. The service runs
  `hrtf-pw --target @previous`, so the node's output goes to the recorded sink (WirePlumber's link-group check alone would also
  prevent a loop, but then the session manager picks the output). `status` exit 0 only when service active, node reachable
  and not fatal. Unit template: `templates/hrtf-linux.service` (no [Install]; nothing is installed or enabled by the repo).
  Logic unit-tested with a fake runner; NOT run against the live system (M2 safety rules).
- D-028 (2026-11-02, OWNER, top priority) LOCATION FIDELITY: content must never be rendered at a different location than the mix intended. Game stereo can carry rear/height cues (spectral shaping, ITD/phase, reverb ratio, binaural game engines); the current upmix ignores ITD/phase and spectral cues and places direct content in the front hemisphere and ambience at +-110 deg, which violates this. Rule to implement: relocate only content provably amplitude-panned (high coherence, level difference, no ITD/phase or spectral cue pointing elsewhere); otherwise pass the original cues through unchanged and level-matched (no guessed direction). Needs a design pass (confidence per band, passthrough path, ITD-aware estimator) before further upmix tuning. Onset-collapse and fixed +-110 ambience must be re-examined against this.
- D-030 (2026-11-02, round 3 item 1, owner-approved) Upmix onset rule: per block, r = fresh broadband analysis power /
  smoothed history (before the update), dB; band coupling β -> β + (1-β)·clamp((r - onset_db)/onset_ramp_db, 0, 1),
  `UpmixParams::onset_db = 3`, `onset_ramp_db = 3` (fully broadband at >= 6 dB). Broadband estimates = gains flat across bins =
  no circular aliasing of the onset into the samples before it (clean leakage -27.1/-44.6/-47.1 -> -131.9/-133.6/-131.5 dB at
  B=64/128/256). Chosen over 4/3 and 6/6 by measurement: 6/6 fixes B=64 only (-59/-52 at 128/256); 3/3 also fixes a 0.2-peak
  click at B=64 (-40.8 vs -22.3 dB with 4/3). Costs, measured: (a) transients only comparable to the background (jump < ~6 dB)
  keep the M2-prep leakage (<= -11 dB re the background in <= B samples at B=64); (b) narrow-band stationary signals fluctuate
  per block and trigger it (octave noise 3.4 % of blocks at B=64, 0 % at 256; broadband noise never): two band-disjoint
  octave sources move by up to -29 dB output change at B=64 (-43 at 128); (c) in the 1-2 onset blocks every simultaneous
  source is panned to the broadband (power-weighted) direction (<= 2.7/5.3/10.7 ms), and with loud simultaneous sources
  (~13 dB under the click) the click's own first-block placement is 0.5-2.5 dB worse in waveform error (both variants
  misplace it then; dominant clicks: neutral). Not changed: steady separation (0 triggers), ducking (0.000 dB), levels/DAR
  (identical), recovery time after a click (identical). onset_db = 0 restores M2-prep behaviour.
  NOTE D-028 (owner, top priority, written while this round ran) asks to re-examine "onset-collapse" against location
  fidelity: cost (c) is exactly such a relocation (short). Owner decision needed: keep 3/3, raise it, or 0 pending the
  D-028 design pass.
- D-031 (2026-11-02, round 3 item 2) Click leakage metric = CLEAN metric: background silent from 2B+600 before the click
  block to the end of that block (the baseline's click-block frame is silent, cannot alias). Gate -25 -> -100 dB (measured
  -131.9/-133.6/-131.5; -100 = ~30 dB above the f32 floor and below any partial engagement of D-030). The old metric (silent
  only until the click) measured the baseline's backward aliasing of the post-click background (-41 dB with the rule).
  Report-only: 0.2-peak click -42.1/-35.7/-40.0 dB. Re-steer gate -5 unchanged (-12.2/-9.4/-7.6 dB).
- D-032 (2026-11-02, round 3 item 3, owner-approved) Pan curve: in-cell position m = μ²(3-2μ) (smoothstep, zero slope at the
  grid points) inside the coherence-normalised pan (D-021). Moving-pan spurious flat -42.4/-42.9/-39.2 -> -44.8/-46.6/-38.7,
  weighted (causal LR4 HP 200 Hz + LP 12 kHz) -44.6/-44.2/-42.3 -> -54.3/-49.5/-43.9 dB. New weighted gate -51/-46.5/-41 dB
  (B=64/128/256, ~3 dB margin); flat gate -38 kept (B=256 -38.7, +0.5 dB vs linear: dominated by the EQ's out-of-band lift).
  No level cost: static pink on/mid-cell 0.00 dB, narrow-band in-cell level extremes identical, DAR worst -0.39 -> -0.36 dB.
  Cost: in-cell position pulled toward grid points by <= 0.096 in weight (~0.5° of a 5° cell); per-block gain step of a
  fast pan up to 1.5x the linear one at mid-cell (0 at grid points), see DESIGN round 3 (item 8).
- D-033 (2026-11-02, round 3 item 4, owner-approved; supersedes D-018's per-channel target for 5.1/7.1) Surround balance: every
  directional speaker is calibrated to the same total two-ear pink power T/N (T = sum of the downmix totals of the N
  directional channels; `Layout::calibration_targets`): 5.1 4/5, 7.1 5/7. Decorrelated equal-power pink over all directional
  channels still equals the BS.775 downmix total (D-016; measured -0.01/+0.00, -0.00/+0.00 dB). Single speakers: ear sums
  within 0.001 (5.1) / 0.003 dB (7.1) of one another; vs their own downmix level fronts/centre -0.97 / -1.46 dB, surrounds/
  backs +2.04 / +1.55 dB (the downmix's -3 dB on surrounds is a fold-down convention, not a speaker level). LFE unchanged
  (D-003/D-011). Mono/stereo/upmix unchanged (already equal).
- D-034 (2026-11-02, round 3 item 5) Hygiene: (a) equalised diffuse field asserted in tests/eq_response.rs: 20-40 Hz <= 0.5,
  50 Hz-10 kHz <= 0.7 (worst +0.61), 12.5-16 kHz <= 1.2 (12.5 kHz +1.08: the review's ±0.65 holds except this band), 20 kHz
  <= 0.75 dB. (b) LF split delay (D-019) is 4 samples for KEMAR at 48 kHz with the 24 dB cap (1 with 20 dB; "0" was stale);
  shallow optimum (-0.90 dB at 0 vs -0.80 at 4); unit test pins it. (c) dead `SourceModel::cross` removed. (d) upmix pink
  checked at B=64/128/256 (+0.13/+0.30, +0.04/+0.04, +0.02/-0.01 dB); the B=64 L/R difference is realisation-dependent
  estimator noise (mirrors exactly on channel swap; mean bias +0.22/+0.11/+0.05 dB at 20/40/80 ms smoothing), not a defect.
  (e) Rust 1.99 clippy: MAC kernels / .hrir reader use `as_chunks` (same arithmetic; CPU A/B 0.98-1.03).
- D-035 (2026-11-03) Upmix v2 Stage 1 (D-028): classify + passthrough, `UpmixParams::mode` auto (DEFAULT) | relocate |
  passthrough (`hrtfctl render --upmix-mode`). Per band, keep evidence from the per-bin smoothed (50 ms) L·R* cross-spectrum:
  non-real coherence ν (rectified Σ|Im| minus a coherence-aware noise floor 0.68·sqrt((1-γ²)/N_eff), plus anti-phase Re) and
  non-real share q; e = ramp(ν; 0.25, 0.40)·ramp(q; 0.30, 0.45), statistics over ≥ 2.5 kHz per band, lifted to the
  power-weighted mean, backlash 0.2, held while N_eff < 2; onset rule never sees them. Split `sqrt(w)` kept / `a_p(w)` HRTF
  with assumed cross term ρ = 0.12 (pure power complementarity measured +0.9 dB at w = 0.5 on binaural content; with ρ:
  within 0.5 dB, `render::tests::partial_split_level_probe`). Kept path bypasses HRTF AND DF EQ: its 2B-frame spectrum
  (gain/(2B)·e^{-jωd}) is added to the DF EQ stage's output spectrum before the inverse FFT (no extra FFT, 0 latency), d =
  LF-split direct delay so LP + HP stays the LR4 allpass; level gain from `Calibrator::keep_gain` (1.0000). w = 0 everywhere
  → pre-v2 output bit for bit; relocate = pre-v2 bit for bit (golden fingerprints in tests/upmix_v2.rs, CLI cmp 104/104
  location items). Location gate B=128: class 1 identical (cp_lin gc 0.0), class 3 lateral gc 22.7 → 0.0 / FB 0.08 → 0,
  class 5 and class 2 identical per item, class 6 binaural moving 33/20 → 1.8/1.2°. CPU A/B (loaded host) new/old 1.00-1.02.
  No existing gate or test changed. Not yet Opus-reviewed; no listening yet.
- D-036 (2026-11-03) Stage 1 gate reading (needs owner/Opus sign-off; NOT a loosening of an existing test): (a) matrix and
  phase-coded content (class 4, and `move_uhj_circle` in class 6: 40.7 → 67.1°, bypass 70.0°) passes through by D-028
  ("not provably amplitude-panned"), so `location_eval.py gate` reports those 9 items as regressions vs the relocate
  baseline; treated as informative like class 4 until Stage 5 (decode) or an owner decision to relocate phase-coded content.
  (b) The design's absolute class-3 target (gc ≤ 5°, FB = 0) is NOT met: mean 21.6°, FB 0.11, entirely from the 6
  median-plane items. MIT KEMAR normal-pinna is L/R symmetric, so az 0/180 (any el) binaural is L == R bit-exact,
  indistinguishable from a centre pan (which class 1 requires relocated). Lateral class-3 items: gc 0.0, FB 0. Owner decision
  whether exact-mono content should be relocated to the front (current) or passed through.
- D-040 (2026-11-03) M3 per-stream routing = one Lua hook, no config-only rule. WirePlumber 0.5 `stream.rules` only edits a
  local copy of the properties (used for state restore), it cannot set `target.object`, so a config-only rule is not
  possible; PipeWire-side `stream.rules` / `pulse.rules` could, but would bypass WirePlumber and not know whether the node
  exists. Mechanism: `SimpleEventHook` on `select-target`, `before = linking/find-defined-target`: stream matches a rule with
  profile `spatial` -> `event:set_data("target", hrtf sink)`; everything else is left to the normal policy (nothing is moved,
  unlinked or written to metadata). Degrades by construction: sink absent -> default sink; sink returns -> WirePlumber's
  rescan re-routes. Skipped: non-`Stream/Output/Audio`, the node's own `<sink>.output`, same `node.link-group`, streams with an
  explicit `target.object`/`node.target`/metadata target (user choice wins). Rules: `[routing]` in hrtf.toml, matched with
  WirePlumber's own rule syntax (exact, `~regex`, `!neg`; all keys AND, last matching rule wins, `default` otherwise).
  WirePlumber's Lua has no `io`, so `hrtfctl routing print` renders the rules to a conf.d snippet (`hrtf.routing`,
  `hrtf.routing.rules`); WirePlumber restart after edits. Scripts live in `~/.local/share/wireplumber/scripts/` (not the
  config dir). Caveat: `hrtfctl on` makes the node the DEFAULT sink, so "bypass" streams follow the default onto the node;
  with routing use the node as an explicit target only (do not run `hrtfctl on`), `--target` keeps its output on the real sink.
  Tested isolated (null sink + fake `hrtf.sink` + pw-cat streams): role/regex match -> sink, others + explicit target -> default,
  sink absent -> all default, own-output guard, re-route on return.
- D-050 (2026-11-03) Per-launch enable: `hrtfctl run -- %command%` + node leases. Owner requirement: enable via a Steam launch
  option, auto-disable when the game ends, without touching the default sink (unlike `hrtfctl on`, D-027). Mechanism: the node
  gets a `lease` control request (connection held open = one lease, D-025 socket) and `--exit-when-idle[=SECS]` (rule in
  DESIGN, "Leases"): exit after SECS (default 5, `[node] idle_grace_s`) with 0 leases (D-060: the original "idle sink"
  heuristic was removed). The wrapper starts the node through `systemd-run --user` (NOT as a child: Steam's reaper waits for all
  descendants, and the node is shared between games) (no `--target` since D-062); if a node already runs it just
  leases it, and a node started by `hrtfctl on` is never stopped (no flag). The child gets PIPEWIRE_NODE and PULSE_SINK only;
  failures run the game plain with a loud warning. Cases: wrapper SIGKILL -> kernel closes
  the lease socket -> node exits after grace; two games = two leases, one node; node killed while leased -> PipeWire falls back
  to the default sink (apps targeting a vanished node), game audio continues without hrtf. Tested: unit (parse, env, fake
  runner/control, real sleep/sh children for exit codes/env/signal forwarding, real socket lease counting, idle rule) and one
  live smoke (own `hrtf.smoke` node, `--target none`): lease 1 while running, node exited ~4 s after the wrapper ended / 6 s after SIGKILL.
  NOT tested live: systemd-run start path, a real game, pressure-vessel env passthrough.
- D-060 (2026-11-03) Idle rule = leases only. Review finding: the D-050 "sink busy" test (RT cycles advanced in the last tick) never
  fired as intended, because the node's cycles tick whether or not any stream feeds it, so it only delayed exit to 2*grace. Removed:
  `IdleTracker::tick(now, leases)` exits after ONE grace period with 0 leases, only when started with `--exit-when-idle`. The
  idle clock still starts after the first engine build (cap 60 s). Consequence, accepted: audio that outlives every lease (a
  game whose launcher lost the lease, see D-061) is cut over to PipeWire's fallback once the node exits; it is not "kept alive
  because it is playing". Tested: unit (real rule incl. lease resets and arbitrarily long leases) + live (node exited 5 s after
  its last lease, log line "no lease for 5.0 s").
- D-061 (2026-11-03) Lease lifetime and exit race. (a) `hrtfctl run` lets the game process inherit the lease socket (FD_CLOEXEC
  cleared in the child only, `pre_exec`): the node sees EOF only when EVERY holder is gone. Fixes launchers that background the
  real game and a SIGKILLed wrapper (the game itself keeps the lease). Limit: a container/launcher that closes inherited fds
  (pressure-vessel may) degrades to the old behaviour (lease ends with the wrapper/launcher). Our own copy is dropped when the
  command returns. Tested: unit/real (`sh -c 'sleep 2 &'`: lease still held after the wrapper's child exited, EOF after the
  sleeper; not inherited when not requested) + live (wrapper returned in 0.2 s, `leases: 1`, node left 5 s after the sleeper).
  (b) `Leases` has a closed bit: `close_if_idle` (idle expiry) and `acquire` race on one atomic, signals and a lost connection
  `close()` it; once closed, `lease` answers `error: exiting` and `status` shows `exiting: true`. `hrtfctl run` then treats the
  node as not ready, waits (<= ~5 s) for it to disappear, starts a FRESH node and leases that once; if that fails the game runs plain
  with a warning. (No lease is ever acknowledged by a node that is about to vanish.)
- D-062 (2026-11-03) PipeWire connection loss + no `--target` in run mode. (a) The node watches the core (`error` on id 0 with
  EPIPE/ECONNRESET) and both streams (Error, or Unconnected after having connected): it closes leases, logs ERROR, quits and exits
  1 (a systemd `Restart=on-failure` service then restarts it). `status` has `pipewire: connected|lost` and `hrtfctl status`
  exits 1 if it is not `connected`; `hrtfctl run` readiness requires a live connection and no `exiting`. An idle/signal exit is
  not a "loss" (the disconnect during shutdown is ignored). Live (isolated instance): killed PipeWire -> node exit 1 in < 2 s,
  idle exit stays 0. (b) `hrtfctl run` starts the node without `--target`: the node's `node.link-group` already prevents loops,
  WirePlumber links its output to the default sink and moves it when the default changes; this also removes the run wrapper's
  `pw-metadata` read (it could read a stale/absent `default.configured.audio.sink`). `--target @previous` remains for the
  `hrtfctl on` service unit only (D-027). Verified in an isolated PipeWire 1.4.2 + WirePlumber 0.5.8 (own runtime dir, two null
  sinks, no devices): output linked to the default sink and followed a switch of `default.configured.audio.sink`.
- D-063 (2026-11-03) Cheap hardening. Control socket: request lines bounded to 4 KiB with a 2 s total deadline, every connection on
  its own thread (cap 128), so a silent client cannot stall accept; `bind` pings 3x (0.3/0.6/1.2 s) and removes a socket only on
  connection-refused/missing, otherwise refuses to start ("may be live but unresponsive"). `hrtfctl run`: readiness bounded by
  wall time (~10 s); signal forwarding via a pending bitmask consumed by exactly one `swap` (no double delivery) and
  `waitid(WNOWAIT)` before unpublishing the pid and reaping (no signal to a recycled pid); the direct-spawn fallback logs to
  `$XDG_STATE_HOME/hrtf-linux/node.log` and is reaped by a helper thread; `hrtfctl off` (and `on`/`status`) treat a corrupt
  state.json as "previous unknown" with a loud warning, `off` still clears/restores the default, stops the service and rewrites
  the file. `hrtfctl on` refuses (default sink untouched) when a node with the same name answers but the service is not active
  (a `hrtfctl run` node that would vanish when its game ends).
- D-064 (2026-11-03) HRIR path resolution (config copied away from the repo broke `../data/...`): absolute path; relative to the
  config file; then by file name in `$HRTF_LINUX_DATA` (`<d>/<name>`, `<d>/hrtf/<name>`), `<exe>/../../data/hrtf` (repo build),
  `<exe>/../share/hrtf-linux/hrtf`, `/usr/local/share/hrtf-linux/hrtf`, `/usr/share/hrtf-linux/hrtf`. Not found = loud error
  listing every path tried. The shipped `config/hrtf.toml` keeps `../data/hrtf/...` (works in the repo and, via the name
  fallbacks, after copying). Routing docs: the WirePlumber script goes to `~/.local/share/wireplumber/scripts/` (WP 0.5; the
  old `~/.config/.../scripts` comment was wrong); Proton/Wine rule examples added to wireplumber/README.md, marked UNVERIFIED.
- D-090 (2026-11-03) Idle exit also needs "no linked input". Review finding: a stream with `node.dont-reconnect` (PA_STREAM_DONT_MOVE
  via pipewire-pulse) stays alive but unlinked, i.e. the game goes SILENT, if the node exits under it. The node now tracks `Link`
  objects with a registry listener on the main-loop thread (non-RT; `link.output.node`/`link.input.node`) and treats "a link whose
  input node is our capture node" as busy. `IdleTracker::tick(now, leases, linked)`: exit after one grace with 0 leases AND no
  linked input (the grace clock restarts when the last link goes away); hard ceiling `LINKED_CEILING` = 10 min of lease-less time
  with a link still present, then exit anyway with an ERROR log. Leases > 0 still keep the node indefinitely. Cost: an IDLE (paused)
  stream that stays linked to `hrtf.sink` keeps a lease-less node up until the ceiling. Not covered: the node being killed/crashing.
  Tested: unit (pure rule) and live, isolated instance.
- D-091 (2026-11-03) Control-socket bind lock + run-mode env. (a) `control::bind` takes `flock(LOCK_EX|LOCK_NB)` on `<sock>.lock` before the
  stale probe/remove/bind and returns it inside `SocketGuard`, so it is held for the node's lifetime; a second same-name node
  fails at once ("in use"), exactly one node serves. `SocketGuard` removes the socket only if dev/ino still match the one this
  node bound (a loser or a replaced file is never deleted). The `.lock` file is never removed. Tested with real sockets
  (3 concurrent starts on a stale socket: one winner, its socket intact). (b) `hrtfctl run` passes `--target ""` to the node, so a
  `[node] target` in the user's hrtf.toml no longer applies in run mode (D-062 held only without a config target), and forwards
  `HRTF_LINUX_DATA` / `XDG_CONFIG_HOME` (when set) with `systemd-run -E`, because the unit gets the user manager's environment.
  (c) `wait_gone` has the same wall-time budget as `wait_ready` (~10 s).
- D-092 (2026-11-03) Lease-lifetime claims corrected (README, D-061). Under pressure-vessel the inherited lease fd probably does not
  enter the container (`--pass-fd` is opt-in; NOT verified here): only hrtfctl's own copy holds the lease. Fine while hrtfctl waits for
  its direct child, but a SIGKILLed/OOM-killed hrtfctl drops the lease and the node exits after the grace (mitigated by D-090 while a
  stream is linked). Outside containers the node lives as long as ANY descendant holds the fd (browser, updater, wineserver). The
  direct-spawn fallback leaves the node under Steam's reaper (Steam shows the game running until the node exits; Stop kills a shared
  node). The wrapper returns the child's exit code, 128+n for a signal-killed child (not re-raised); Ctrl-C reaches the child twice
  (process group + forwarding). "Never blocked or silenced" was an overclaim: only the failed-start path is guaranteed.
- D-070 (2026-11-03, Stage 1.1 = Opus review findings 1-4 of Stage 1; supersedes D-035's classifier details, split/kept path
  unchanged) Classifier: per bin smoothed (100 ms, was 50) L·R*, |L|², |R|²; per band (≥ 2.5 kHz range) AND one broadband range,
  power-weighted means over bins ≥ 300 Hz (no DC/Nyquist, none < -30 dB re the range mean) of |C/n|², (Im C/n)², Re C/n.
  QUADRATIC estimates (finding 2: a rectified sum hides a coherent part under noise): incoherent floor |C/n|² = R/N_eff,
  R = 1.42 (white-noise calibrated, 1.36-1.46 over B); g² debiased coherence; ν = RMS coherent Im + anti-phase Re beyond one
  floor; q = ν / (|Re| + ν_im) = non-real share of the COHERENT part (DRR-independent). Evidence = ramp(z; 3, 5) · ramp(ν; 0.08,
  0.15) · ramp(q; 0.30, 0.45) · (1 - mixture veto); z = Wilson-Hilferty significance with m = (Σn)²/Σn² effective bins (finding
  4's narrowband floor; small-m chi-square tails gave false keeps). Mixture veto (Stage 1 limit 3 kept): Re mean ≥ 0.1-0.2 at
  1 - g ≥ 0.25-0.4 (a pan part in a band that is not one coherent source; measured class 5 pan45+bin150: Re 0.1-0.5, g 0.5-0.69;
  single binaural g ≥ 0.74 at B ≥ 128). Coupling (finding 3): a band with significant coherent content of its own (zc) decides
  itself (a pan vetoes), a band without it follows the broadband evidence × `keep_coupling`. Onset rule for the classifier
  (finding 1; the direction onset rule D-030 never touches w): band power ≥ 6..12 dB over max(smoothed, previous block), carried
  one block: a fresh frame that is real (q_fresh ≤ 0.1) relocates at once, otherwise it is KEPT (one frame cannot tell coherent
  from uncorrelated content: measured cross-bin phase coherence / Cauchy-Schwarz ratio distributions overlap); the smoothed
  statistics count from 2 effective frames and may move the target back to relocation only from 6. Weight (findings 4/5):
  Schmitt target (on ≥ 0.5 + h, off ≤ 0.5 - h, h = `keep_hysteresis` 0.2), w slews toward it, full swing 30 ms (≤ 0.18 per
  block up to B = 256), one block at onsets; bands < -40 dB re the loudest hold. Measured (reviewer scenarios, before → after,
  B = 64/128/256): binaural burst relocated 57/62/77 % → 1.8/1.8/1.8 % (after a pan 0/1.6/1.3 %, cargo test ≤ 10 %); pink
  binaural 60 + uncorrelated bed keep @+10/+5/0/-5 dB 0.95/0.80/0.12/0.00 → 0.99/0.99/0.85/0.21 (B=128), with its own reverb
  1.00/0.99/0.95/0.36; binaural footsteps over a bed 30 dB down 0.16 → 1.00; bin<2k+pan>2k pan bands 0.73 → 0.00, pan<2k+bin>2k
  scatter 0/1/0/1 → 0 0 0 0 0 1 1 1 (B = 64: band 6 stays relocated, limit); steps of w > 0.2 outside onsets: 0 in every scenario.
  Location gate (tools/location_eval.py, classes 1-6 vs relocate, B = 64/128/256): no regression outside the D-036 matrix items;
  class 1 cp_lin 0.0, class 3 lateral 0.0 / FB 0, class 5 = relocate (32.2 at B=128), class 6 17.9 → 16.8. CPU (loaded host,
  interleaved A/B, 3 pairs) upmix rows new/old 1.01-1.03; no allocation, 0 added latency.
- D-071 (2026-11-03, NEEDS Opus/owner sign-off: changes an existing test) `tests/upmix_v2.rs::cp_lin_pan_still_relocated`: for the
  amb = 1 variants (cp_lin pan + equal-level uncorrelated ambience STARTING TOGETHER from silence) the start-up transient is now
  exempt: w may be > 0 for ≤ 6 blocks + one 30 ms release, then w == 0 and the output bit-identical to relocate (checked from
  16384 samples after). Reason: D-070's onset rule (finding 1, "low confidence falls toward passthrough"); one frame of that
  mixture is undecidable. amb = 0 (pure pans, every az, every B) unchanged: w == 0 everywhere, bit-identical. Measured start-up
  keep: 29/17/11 blocks at B = 64/128/256 (= 39/45/59 ms, corrected by D-083; was misstated as ~40 ms), at its own stereo
  position (no front/back error).
- D-072 (2026-11-03, finding 5) A partial split IS a comb: `render::tests::partial_split_comb_probe` (bed-free binaural 30/90/150,
  forced w): per-bin output vs the interference-free power sum of its two parts, 500 Hz-16 kHz, p1/p99 = -17..-19 / +3 dB at
  w = 0.25, 0.5 and 0.75 (w = 1 flat). Hence D-070's binary target + slew: partial w only during ≤ 30 ms transitions; measured
  partial share (0.1 < w < 0.9 cells) 0.000-0.033 over the cargo-test scenarios (binaural + bed DRR 0 the highest).
- D-073 (2026-11-03, finding 6) Docs: `keep_hysteresis` doc now matches the code (0.2, Schmitt), `keep_im_*` documents the floor.
  Haas 10 ms (480 samples): the delay exceeds the 2B analysis frame at B ≤ 128 (and nearly at 256), so no frame holds both
  channels' copy of the same sound: it reads as uncorrelated and is wrapped to ±110° exactly as before v2 (measured w = 0;
  white +1.2 dB, as relocate). No cheap fix: consistent-delay detection needs a cross-frame (lagged) cross-spectrum = extra
  history and FFTs; documented limit. Short Haas delays are kept (measured 0.5 / 0.6 ms: w = 1).
- D-080 (2026-11-03, Stage 1.2 = Opus re-review finding 1, HIGH) One-channel onset in the classifier (`spatial.rs`
  `one_channel`): hard-panned footsteps (cp_lin az 80..90) over an uncorrelated bed were kept for each step's first ~35 ms
  (+ 30 ms slew): the weak channel is pure bed, so the fresh frame's cross-spectrum S·N* looks ~0.5 non-real and D-070's
  "not real → keep" fired; the -40 dB one-channel rule never applies with a bed. ILD alone cannot separate it from a lateral
  binaural source (same order of ILD). Discriminator = coherence of the weak channel against its OWN history: with new content
  in the louder channel only, Im C = Im(S·W_old*) and E Σ(Im C)² = ½ Σ P_loud,raw · P_quiet,hist (chi-square, m effective
  bins); a binaural far ear above the bed adds a non-real part far above that. Test: louder channel ≥ 6 dB over its history
  and ≥ 6 dB dominant, quieter channel within 10 dB of its history this block and the previous one (no decaying tail, not
  empty: a stale pan history after a burst read as a "bed", measured class 7 v2_binburst_after_pan gc 0 → 15° before this
  condition), Σ(Im C)² ≤ noise·(1 + 3·sqrt(2/m)), Re C ≥ −6 σ (few-bin tails: −3.4 σ measured on a bed). Decided on the
  broadband range (gates the bands; a band-level rule relocated binaural high bands where the far ear is under the bed:
  0.998 → 0.75 kept at B = 256), held one block (target AND w frozen; the held decision applies next block unless confirmed:
  the hold must not slew, measured 1.000 → 0.969) and confirmed by the next block (ITD race: the far ear can miss the first
  block: measured relocations of binaural onsets at B = 64), then relocated at once (fast swing). A band-power "weak channel
  did not rise" rule (first attempt) could not separate az 80-88 pans (weak pan part near the bed) from DF-equalised
  binaural. Measured, before → after, B = 64/128/256, keep of step energy, reviewer harness: az90 bed-30 0.70/0.83/0.82 →
  0/0/0; az88 bed-20 0.61/0.81/0.80 → 0/0/0; az85 bed-10 0.57/0.35/0.38 → 0/0/0; az80 bed-10 0.29/0.26/0.26 → 0/0/0 (worst
  az −90: ≤ 0.036); ~80 flips/2 s → ≤ 4; `tests/upmix_v2_stage12.rs` (own signals): ≤ 0.044 everywhere. Lateral binaural steps az 60/80/90/−90
  over beds: within 0.01 of Stage 1.1 (harness bed-10 B=64 0.927 → 0.923; DF-equalised bed-20/30 ≥ 0.929); binaural bursts
  after silence / after a pan 1.2 % / 0.0-1.0 % relocated (unchanged).
- D-081 (2026-11-03, finding 2, MEDIUM) Real-frame run: a band whose raw frame is real-positive (non-real share ≤ 0.1, frame
  ≥ −20 dB re its smoothed history) for 3 consecutive blocks gets target 0 whatever the smoothed statistics say. Cause: a louder
  kept binaural event dominates the power-weighted 100 ms statistics for ~230 ms (τ·ln 10) and a continuing pan never
  triggers the fresh-pan rule. A pan's frame is real to rounding; a binaural frame is ≤ 0.1 real only near the median plane
  (limit 1) or for tones whose interaural phase passes 0. Measured (binaural steps 120° over a continuous pan −20° 10 dB down,
  pan bed kept share, B = 64/128/256): 0.24/0.33/0.34 → 0.14/0.21/0.25 (reviewer harness), 0.47/0.52/0.45 → 0.28/0.32/0.35
  (DF-equalised source, cargo test bound 0.37); flips unchanged (59-80/2 s: two per band per event, the minimum for kept
  events over a relocated bed). The remainder is the pan's share DURING the events (a mixture) plus the 30 ms slew.
  Costs: the binaural tail below the pan is relocated with it (binaural 90 over pan 30 −10 dB: kept 0.85/0.96/0.97 →
  0.82/0.89/0.95); binaural sine sweep 60 kept 0.64-0.68 → 0.62-0.66; binaural 120 over an EQUAL-level pan (a mixture, mostly relocated
  anyway) 0.25/0.15/0.10 → 0.21/0.13/0.08. Faster recovery via de-weighted / normalised smoothing
  was rejected: it changes every steady-state statistic the Stage 1.1 gates rest on.
- D-082 (2026-11-03, finding 3, LOW-MED, documented, NEEDS owner sign-off) Pan + panned early reflection (a delayed copy at
  another pan position) is a coherent time-offset (comb) mixture; keep vs relocate depends on delay, level and B (pan 0 + 1 ms
  az +80 −3 dB: keep 0/0/0.31 at B = 64/128/256; 0.5 ms: 0.46/0.65/0.63; pan 30 + 1 ms az −80: 0.45/1/1; 2 ms: 0). Unchanged
  by Stage 1.2. Both outcomes are bounded (kept = the game's own cues; relocated = the pan's position); a consistent rule
  would need a delay estimate per band (lagged cross-spectrum, extra FFT/history, cf. D-073). Stage 3 candidate.
- D-083 (2026-11-03, finding 4, DOC) D-071's start-up numbers corrected: the hold is 29/17/11 blocks = 39/45/59 ms at B =
  64/128/256 (not "~40 ms"), it triggers only with ambience ≥ −6 dB re the source (amb 0.5: yes, 0.25: never), and gaps under
  ~150 ms do not retrigger (re-reviewer; 100 ms gap measured: output bit-identical to relocate after the gap). DESIGN §7 limit 6.
- D-100 (2026-11-03, OWNER) Personalisation is now a planned RELEASE feature, superseding D-008 for the future (D-008 still holds for the current dev build: no per-user HRTF or per-headphone EQ yet). Idea: the app accepts an ear photo and selects/blends the closest openly licensed measured HRTF. Owner will supply a photo of their own ear as a test input later. Constraints and order: (1) listen to the base renderer first; (2) replace KEMAR with an openly licensed dataset (HUTUBS CC BY 4.0 is a candidate: has head/ear geometry; verify licences incl. CIPIC); (3) add listening-based subject selection (cheap, no photo); (4) then photo-based matching (needs scale reference e.g. a coin/card, local feature extraction, enough subjects; unproven to beat (3)). Photo processing must run locally (privacy). The renderer is dataset-agnostic (SOFA via tools/sofa2hrir.py); EQ and calibration are recomputed per dataset at load.
- D-101 (2026-11-03, OWNER) First personalisation method = listening-based "optometry style" selection (`hrtfctl fit`): A/B knockout over ~8 cluster representatives, nearest-neighbour refinement, plus objective front/back/elevation tasks; design in docs/DESIGN-personalise.md. Photo matching deferred. Needs the open multi-subject dataset first.
- D-101 revised (2026-11-03, OWNER): `hrtfctl fit` is an aspect-by-aspect adaptive test (extremes A/B, 1-2 follow-ups to hone, next aspect): head size (ITD scaling), pinna scale (frequency scaling, unverified literature), elevation-cue strength, optional base subject. Prototype on KEMAR before the open dataset exists; ship only if objective front/back/elevation tasks beat the unscaled default. See docs/DESIGN-personalise.md.
- D-102 (2026-11-03, OWNER IDEA; room lever BUILT as an option 2026-11-03, see D-110..D-114; tonal shelf not built) Closed/open headphone toggle (`[headphone] type = open|closed`): two coarse classes only (keeps D-008: no per-model EQ). Main lever = optional room/early-reflection amount after the HRTF (closed-back defaults to more, open-back to less/none), because anechoic HRTF rendering tends to stay near/in the head (owner listening 2026-11-03: synthetic dry noise items sounded little different from the originals; binaural 160 deg bursts heard plain left). Optional second lever = very gentle class-level tonal shelf (leave out unless listening asks). Depends on an optional room model that does not exist yet and conflicts mildly with the no-tricks rule, so it must be a switch. Prerequisite: owner listens to a REAL game clip with tools/listen.sh first; presets tuned by ear, parameters live-tunable. Open question: room model design (few early reflections vs short synthetic reverb), latency-free, level-neutral (D-016).
- D-084 (2026-11-03) Stage 1.2 Opus review (r13): thresholds not overfit (Z 2..6, fall 6..15 dB, dominance 3..10 dB, run 2..5 move pooled keep <= 0.02); verdict: ship `auto` as default for the first real game test. REQUIRED fix applied by the coordinator (one constant, reviewer-tested: binaural and game sets bit-identical, all hrtf-core tests green): spatial.rs one_channel guard `o.hist[w] >= 1e-5 * o.raw[s]` -> `1e-9` (hard-panned footsteps over a -40..-48 dB bed were falsely kept: 0.30/0.29/0.07 -> 0). Open (Stage 1.3 candidates): (2) hard pan + stereo reverb/ERs starting 0-2 ms after the direct sound is kept (bypass-like, HRTF benefit lost; sparse scenes 0.71-0.73; a raw-mute rule would fix it but costs binaural az90 0.94->0.89 and needs 2-block confirmation); (3) shot+reverb and music+panned FX spend 6-16% of band-blocks at partial w (comb state) with 48-84 flips/2 s: auto is worse than both relocate and bypass there; (4) Re C and fim/kreal sums include DC/<300 Hz bins (restrict to n>0). Owner 0.3 dB observation: caused by Relocate (-0.27..-0.32 dB), not by classify(); passthrough/auto are 0.00 dB. Node has no upmix-mode key yet: add auto|relocate so the owner can A/B in game.
- D-110 (2026-11-03, BUILT, OPTIONAL, default OFF; implements D-102's room lever) Room model `crates/hrtf-core/src/room.rs`, `RenderConfig::room`. Input = the HRTF branch after the DF EQ only: NOT upmix-v2 kept/passthrough content (it carries its own cues/room; `SharedFir2::process_from_acc_split` inverse-transforms the kept spectra separately, added after the room), NOT the stereo LF direct branch (< 250 Hz: low-frequency reflections add little to externalisation and would comb with the L->left/R->right direct path; decision: leave it dry), NOT the LFE. Applies to every layout's HRTF output (stereo upmix/fixed, mono, 5.1/7.1) when on. Structure: N mirrored early-reflection pairs (centres geometric er_first..er_last; per pair one reflection "from the left" read from the left-ear signal and one from the right, second member 12 % later, alternating), each with a near-ear tap and a far-ear tap `spread_ms` later, `shadow_db` down and one damping stage darker; plus a velvet-noise tail (sparse ±1 pulses, independent positions/signs per ear, sources alternating L/R with opposite phase per ear) from 0.6 er_last to tail_ms; envelope -60 dB per decay_ms (ER also 1/sqrt(distance)); 3 cascaded one-pole damping stages (damping_hz, x0.5, x0.25: early near taps < 12 ms / later and far taps / tail). Delays from ms (rate independent, rounded, >= 1 sample), preallocated power-of-two rings, write-then-read so 0 added latency; no allocation/panic (tests/alloc.rs); reset() clears rings/filters. Room off = the old code path (golden fingerprints tests/room.rs). CPU medium +0.12..0.20 % of one core on a host at load ~60 (≈0.06-0.1 % quiet; evidence/room/cpu_ab.md).
- D-111 (2026-11-03) Room level compensation (D-016): amount R = room power / direct power (`amount_db`, = -DRR). Direct HRTF branch scaled by g_d = 1/sqrt(1+R) (light -0.27 dB, medium -0.97 dB: the direct sound IS that much quieter with the room on); taps scaled so the room's total two-ear power = R g_d² (P_L + P_R) of its input, with each tap's damping power gain taken pink-weighted (x |HP_LR4|² when the LF split is on). Mirror symmetry (equal gains per pair side, same tail gain sequence in both ears) makes this independent of the source direction; taps assumed mutually incoherent and incoherent with the direct sound (>= 3 ms). Measured room on vs off, decorrelated pink and pans az 0/45/90, auto/relocate, B=64/128, stereo fixed, 5.1: all within ±0.10 dB (gate 0.5). Pink-weighted impulse DRR light +11.3..12.4, medium +5.7..6.5 dB (design 12 / 6). Not a limiter: a fixed setup scalar. The LF direct branch is not scaled, so the crossover region (~250 Hz) has the HRTF half at g_d (covered by the measured totals).
- D-112 (2026-11-03) Room parameters and presets, ALL UNTUNED STARTING POINTS (tune by ear): `room = off|light|medium|custom` ([render] / `--room`), `[headphone] type = none|open|closed` (`--headphone`) picks the preset only when `room` is not given (explicit room, also `off`, wins): none -> off, open -> light, closed -> medium. custom = medium values as base. Every parameter overridable: config `room_<name>`, CLI `--room-param name=v,...`. Table (light / medium): amount_db -12 / -6; er_first_ms 3 / 3; er_last_ms 25 / 40; er_pairs 4 / 5; decay_ms 200 / 300; tail_ms 80 / 120; tail_pulses 24 / 32; tail_db (tail re early) -3 / 0; spread_ms 0.4 / 0.5; shadow_db -4 / -4; damping_hz 9000 / 7000 (taps per ear: light 8 early + 24 tail = 32, medium 10 + 32 = 42). No tonal shelf (D-008, left out). Config is read at node start: restart the node to apply edits (no live reload).
- D-113 (2026-11-03, FINDING) Owner's "kept output ~0.3 dB quieter than the original" on bin_az+60_el+0 is not a level error: power 0.000 dB (all B, 44.1/48 kHz, every band within 0.03 dB); the kept output is the original through the LR4 allpass delayed 5 samples (residual -137 dB); the allpass changes the crest factor (sample peak -0.71/-1.05 dB L/R). A peak-based comparison reads that as quieter. No fix. DESIGN-upmix-v2 §7 limit 12.
- D-114 (2026-11-03) Room evidence and location gate (evidence/room/): the brief's criteria pass: class 1 pan_cp_lin gc 0.0 deg at off/light/medium on all 11 items; kept binaural cues bit-identical. The full `location_eval gate` (room on vs off) reports 7 (light) / 18 (medium) failures, all on relocated content (other pan laws at 60-75 deg one 5-deg template step, proxies, mixtures, UHJ, median-plane/moving binaural): the metric's 186 ms transfer estimate folds coherent reflections into the cues and has no precedence effect; the direct sound is unchanged by construction (room downstream of classify, on == g_d x off until the first reflection). Accepted as a property of the metric for an OPTIONAL feature; owner listening decides. Externalisation itself is not objectively measurable: IACC/DRR/level/spectrum only (evidence/room/metrics.md).
- D-115 (2026-11-03, OWNER) Game engines already do the room staging (reverb, early reflections), so the room model (D-110..D-114) and the open/closed headphone preset (D-102) are PARKED: code stays, default OFF, no further work unless a listening test asks for it. Consequence: game stereo already carries reverb/ERs, so the Stage 1.2 review finding 2 (hard pan + stereo reverb/ERs starting 0-2 ms after the direct sound is KEPT, i.e. bypass-like, HRTF benefit lost; sparse scenes 0.71-0.73) is likely the COMMON real-world case, not an edge case: it becomes the first Stage 1.3 priority (raw-mute / weak-channel rule with 2-block confirmation, protecting binaural az90 shots), together with finding 3 (partial-w comb state, flips) and finding 4 (restrict Re C / kreal sums to n>0 bins).
- D-150 (2026-11-04, OWNER) Pre-release 0.1.0-pre.1 is cut AFTER the crackle fix (edge-fix agent) and `pinna_strength` land, via `tools/release.sh 0.1.0-pre.1 --publish-github`: local tarball + checksum + local git tag, then a PRIVATE GitHub repo marthofdoom/hrtf-linux with a GitHub pre-release. Owner chose to INCLUDE the unlicensed KEMAR data (D-015) in the private repo; consequence: the git history keeps it forever, so the repo must stay private, and going public requires removing the KEMAR files from history (git filter-repo) and swapping in an open dataset first. The script aborts if an existing repo is not PRIVATE.
- D-130 (2026-11-08) `pinna_strength` s in [0,1] (default 1.0, bit-identical, transform skipped) and `pinna_smooth_oct` (default 1.5, range 0.1..3): setup-time log-magnitude pinna-detail scaling per IR before the diffuse-field EQ and calibration (src/pinna.rs). Detail above ~2.5-5 kHz only; broadband ILD change 0.000 dB; min-phase correction. Reason: owner heard dry footsteps outside as very muffled/hollow; tools/timbre_probe.py showed a -13 dB notch at 8 kHz straight ahead (KEMAR pinna). Smoothing of 0.5 octave left the ~1-octave-wide notch intact, hence 1.5.
- D-131 (2026-11-08) Measured effect, final code: 8 kHz notch straight ahead s=1/0.6/0.3/0 = -13.5/-7.8/-4.6/-3.8 dB (agent) and -13/-7/-4 in tools/timbre_probe.py; the +6/+7 dB hump at 13-14 kHz barely moves (not the dullness source). Location gate s=0.5 vs 1.0: pan azimuths unchanged, SD to the unmodified-KEMAR ideal 0.38 -> 1.5-1.9 dB at the sides, mixtures/reverb/matrix items shift (e.g. mix_bin120 binB gc 5 -> 25): accepted as the cost of weaker spectral cues. CPU +5 % of the upmix. Bench numbers on a loaded host (load ~4).
- D-132 (2026-11-08) ITD side effect accepted: the min-phase correction shifts low-frequency ITD outward by <= 8.8 us at s=0.5 and <= 12.2 us at s=0 (az 135: 401 -> 413 us). Cancelling it added 17 samples of latency (rejected). Lab just-noticeable ITD changes are on the order of 10 us for the best listeners with ongoing noise, so s >= 0.5 is at or below threshold and s=0 is marginal: keep the default at 1.0 until the owner picks by ear; do not go below 0.3 without a listening check.
- D-133 (2026-11-08) Open for pinna_strength: Opus review of src/pinna.rs (cepstrum, lifter, per-IR energy Newton step, tail cut) and the config/CLI plumbing; owner picks the default by ear with tools/listen_timbre.sh. Not decided: a default other than 1.0.
- D-140 (2026-11-08, coordinator within owner priorities D-028 + no gate loosening) Block-edge crackle (owner, real game,
  dense music): root cause = (1) per-bin gains are zero-phase, i.e. ACAUSAL, filters applied circularly in the 2B
  overlap-save frame (block-periodic even with frozen gains: edge/inner d2 2.2-6.0) and (2) the per-block gain switch hits
  every partition at the output block edge (flat time-varying gains 3.0-8.7); shipped 3.7-9.6 on music, 1.6-3.0 on a 100 ms
  pan flick, upmix off ~1.0 (evidence/edge-fix-progress.md). Option A chosen: an OPT-IN synthesis `UpmixParams::synth` /
  `[render] upmix_synth` / `--upmix-synth` = `bin` (default, the shipped per-bin path, bit-identical: all goldens unchanged)
  | `bank` (time-domain: causal identity-summing 2nd-order Q 0.5 subtraction-tree bank, one band per estimator band at the
  estimator band edges, the per-bin gain law evaluated per band, coefficients crossfaded per sample across the block with a
  jump at onsets / classifier onsets / the first block, every grid/ambience/kept feed a true signal FFT'd into its FDL;
  analysis and passthrough unchanged). bank: edge 0.94-1.04 (music + flick, auto + relocate, B=64/128/256; gate 1.15,
  tests/edge.rs), edge_probe 1.00-1.01; every default-path test passes on it unchanged (tests/bank_*.rs copies: clicks -75 dB,
  pre-echo, clean leakage -100 dB, separation, kept shares, robust, levels DAR worst -0.18 dB, alloc 0, zero latency).
  NOT default because: location class 5 (mixtures) 31.9/32.2/33.4 -> 35.8/41.2/39.4 deg at B=64/128/256, front/back flips
  0.25 -> 0.25/0.42/0.33 (e.g. mix_pan45_bin150 pan 5 -> 62 deg, at the rear); classes 1/3 identical, 6 +0.5 deg; CPU
  ~1.85x on dense content (independent noise 3.66/2.15/1.34 -> 6.76/3.94/2.51 % loaded host; B=64 is over the 3 % budget:
  use B >= 128), panned single source 1.05-1.11x. Cause of the class-5 loss (measured): a causal identity-summing split is
  not power-complementary, neighbouring bands carry large opposite-phase parts that cancel only when both get the same
  coefficients; in a mixture they differ and one source leaks into the other band's rendering (steeper filters worse:
  4th order 46.0; 1st order, power-complementary, 34.1 but binaural flips; per-band constant gains in the bin path 32.2 =
  not a resolution effect). Rejected: B (fix only mechanism 2 by crossfade / consistent per-input-block gains: leaves the
  frozen-gain aliasing 2.2-6.0, cannot reach 1.15); C (smoother gains across bins / more coupling: partial, costs band-
  disjoint separation, D-028); D (a better bank: research, no guarantee for class 5); E (linear-phase gain filters: needs
  ~B/4-B/2 added latency, violates the latency non-negotiable).
- D-141 (2026-11-08) Golden fingerprints: the `bin` (default) relocate/auto goldens in tests/upmix_v2.rs and tests/room.rs are
  UNCHANGED (bit-identical). `bank` has its own: tests/bank_upmix_v2.rs `bank_golden_fingerprints` (relocate + auto,
  B=64/128/256). tests/bank_*.rs are generated copies of the default-path test files with every RenderConfig built for
  `bank` (same gates); regenerate them with the snippet in evidence/edge-fix-progress.md when an original changes.
- D-142 (2026-11-08) Research next (not implemented): keep the shipped per-bin magnitudes (so class 5 should stay ~32) but
  make each gain curve CAUSAL: cepstral minimum-phase version of each feed's per-bin gain curve, limited to <= B taps and
  applied in the existing overlap-save frame (removes mechanism 1), plus a crossfade of old/new renders for mechanism 2.
  First-principles cost at B=128: per curve log + IFFT + fold + FFT + exp, plus IFFT/window/FFT to limit the length = 4 FFTs
  of 2B; curves = 2 per active grid feed (L and R coefficient curves differ by gl/gr) + 4 ambience + 2 kept ~= 26 for ~10
  active feeds -> ~100 extra 256-point FFTs/block (~40-60 us per 2.67 ms, ~1.5-2 % of a core) + the crossfade's second
  render (~2x upmix MAC): roughly 2-3x the shipped upmix, i.e. more than `bank`. Open issues: log of zero-gain bins (floor),
  min-phase ringing of deep notches, per-block phase changes of the min-phase filter (needs the crossfade anyway).
- D-160 (2026-11-08) `itd_scale` s in [0.7, 1.3] (head size; DESIGN-personalise aspect 1; default 1.0 = bit-identical, transform skipped; `src/itd.rs`), setup-time on the native set after the pinna stage, before DF curve/resample/trim/EQ/calibration. ITD estimate: peak of the 300-1400 Hz cross-correlation (1-sample grid +-1 ms, then Newton on the exact band-limited correlation): the LF ITD dominates lateralisation of broadband sound and is what the gate measures; threshold-onset ITD rejected (noise-sensitive on the quiet shadowed ear, differs from the LF cue). The ITD change (s-1)tau is applied to the LATER (far) ear only, i.e. the brief's +-(s-1)tau/2 split plus a per-direction common delay (s-1)|tau|/2: a pure +- split moves the lateral near ear (the set's earliest onset) for s>1, shrinking the common lead trim (added latency everywhere else) and moves the median plane for s<1. Anchoring the first arrival keeps lead trim, latency-defining onsets and the median plane exact (tau == 0 directions are bit-identical copies). Only the far ear's absolute arrival differs from the physical model (mean arrival shifts by (s-1)|tau|/2 <= 105 us at s=1.3).
- D-161 (2026-11-08) Fractional delay for D-160 = integer shift + 4th-order Thiran allpass (|H| = 1 exactly, causal). A Kaiser-windowed sinc (64 taps, beta 8) was built first and rejected: its symmetric Nyquist ringing on full-band far-ear onsets near the median plane put -50.7 dB (re the louder ear) before the shifted -60 dB lead at s=0.7 (KEMAR az 174 el -40), i.e. pre-ringing. Thiran: exact LF delay; group delay short by 0.13 / 0.8 / 1.2 samples at 10 / 15 / 18 kHz (44.1 kHz, worst fractional part): an HF precursor of one or two samples at <= -45.8 dB re the louder ear in the same directions; energy more than 3 samples before (lead + shift) <= -60.4 dB (the pre-arrival noise floor). Higher orders (8/16/32) were measured worse on that metric. Advances (s<1) drop the far ear's first samples of pre-arrival 16-bit noise: <= -73.9 dB re the louder ear (gated <= -60). Measured (tests/personal.rs, KEMAR native): ITD ratio vs an independent band-passed xcorr = s within 0.3 of the +-3 %/5 us tolerance at 14 directions for s = 0.7/0.8/1.2/1.3 (e.g. az 90: 700.1 -> 490.2 us at 0.7, -> 910 us at 1.3), 48 kHz composites within 2.6 %; 1/6-oct spectrum 100 Hz-20 kHz <= 0.017 dB, ILD 0.000 dB; native lead trim 16 -> 16 and 48 kHz trim 18 -> 18 at every s; IR 512 -> 519..531 native, 821 -> 904..911 at 48 kHz; transform 19-35 ms.
- D-162 (2026-11-08) Level neutrality (D-016) with itd_scale: calibration recomputed after the transform; pink worst 0.03-0.04 dB, DAR sweep worst -0.33 dB, every tests/levels.rs bound held at s = 0.8 and 1.2.
- D-163 (2026-11-08) `pinna_freq_scale` f in [0.8, 1.25] (pinna size; aspect 2; default 1.0 = bit-identical) inside `src/pinna.rs`, sharing envelope/lifter/energy/min-phase/tail code with pinna_strength: ln|H'| = E + (1-w)D + w s v(w/f) D(w/f), i.e. freq-scale first, then strength; v fades the source out between 20 kHz and Nyquist (no measured detail there: f<1 leaves that part of the band at the envelope); D(w/f) linearly interpolated between bins. For f = 1 the old expression is used: pinna_strength alone stays bit-identical (checked against the pre-refactor code for s = 0/0.3/0.6, all 1420 IRs equal). `PinnaParams::is_identity` = strength 1 AND f 1.
- D-164 (2026-11-08) Measured (tests/personal.rs): frontal notch centre 8265 Hz -> 6521/7098/9455/9935/10349 Hz at f = 0.8/0.85/1.15/1.2/1.25 (ratios 0.789/0.859/1.144/1.202/1.252; equalised 48 kHz composite 0.790/0.859/1.138/1.200/1.250), all within 5 % of f (gated for 0.85..1.2); with strength 0.5 the moved notch also shrinks (depth re 1 kHz -7.3 -> 0.0 dB). Broadband ILD change 0.000 dB on all 710 directions; LF ITD change <= 7.9 us (pinna.rs bound 15, checked at the NATIVE 44.1 kHz rate only; review: at 96 kHz, f = 0.8 reaches 17.6 us); 10 %-onset change <= 1 sample. Transform ~275-290 ms; IR 512 -> 667..681 native, 821 -> 1146..1150 at 48 kHz.
- D-165 (2026-11-08) Known side effects of pinna_freq_scale, accepted pending Opus review / owner: (a) f = 0.85 lowers the stereo-upmix 4 kHz OCTAVE level to -3.94/-4.17 dB (KEMAR default -3.42/-3.64, existing coloration bound +-4.0): the notch moves into that octave; printed as a known exceed in tests/personal.rs, not gated; pink (the D-016 reference) <= 0.06 dB and DAR <= -0.37 dB at f = 0.85 and 1.2, all other bounds held. Existing tests and bounds unchanged. (b) f = 1.25 (alone or with itd 1.3) shrinks the 48 kHz lead trim 18 -> 17: the min-phase correction lifts the pre-arrival measurement noise just past -60 dB, so every onset is 1 sample (21 us) later; f = 0.8..1.2 and every itd_scale keep 18. (c) Longer IRs: B=128 bench (host load ~5, two runs) stereo upmix independent noise 2.13-2.18 % of a core default -> 2.18-2.23 itd 1.3, 2.22-2.26 itd 0.7, 2.25-2.26 f 0.8, 2.37-2.40 itd 1.3 + f 1.25; panned 1.69-1.70 -> 1.67-1.83 %. No audio-thread code changed; latency_samples unchanged.
- D-166 (2026-11-08) API for `hrtfctl fit`: `hrtf_core::PersonalSettings` {pinna_strength, pinna_smooth_oct, itd_scale, pinna_freq_scale} (Default 1/1.5/1/1; `new` validates; `set/get/KEYS`; `Display` = `[render]` TOML lines that hrtf-pw parses back) and `PersonalSettings::build(&raw, rate) -> Hrtf` (order: pinna freq-scale -> strength -> ITD; then DF curve/resample/trim/EQ; calibration in `Renderer::new`). Build per trial 125-140 ms identity, ~180-210 ms itd only, ~420-540 ms with a pinna knob (0.5 s target met marginally; cache the pinna stage if the tool needs faster). Location gate (vs a fresh default run; the metric's templates are UNMODIFIED KEMAR, so knob != 1 reads as a shift by construction and the metric cannot judge personalisation): class-1 pan gc 8.7 -> 11.4 (itd 1.2, placed further out) / 22.1 (itd 0.8, elevation/rear template matches) / 18.1 (f 1.15) / 22.2 (f 0.85); gate failures 20 / 43 / 92 / 101; reported, not gated (evidence/personal-knobs-progress.md). Open: Opus review of itd.rs, the pinna.rs warp, personal.rs and plumbing; owner listening.
- D-167 (2026-11-08, coordinator) Resolves D-165a/b: the calibration tool (`hrtfctl fit`) searches pinna_freq_scale only within 0.88..1.20 (below ~0.87 the 4 kHz octave level bound is exceeded; at 1.25 the lead trim shrinks one sample = +21 us latency), itd_scale 0.80..1.20, pinna_strength 0.30..1.00. The config still accepts the wider documented ranges. The location-gate numbers for any non-default knob are reported, not gated: the metric references unmodified KEMAR. Fit procedure per aspect (max 3 trials): (1) low extreme vs high extreme; (2) winner vs midpoint(winner, default); (3) best vs default; "same" at step 1 keeps the default and skips the aspect. Aspect order: itd_scale, pinna_freq_scale, pinna_strength, upmix_synth (bin vs bank on a dense music clip). v1 is all subjective A/B; an objective front/back task is a possible v2.
- D-170 (2026-11-08) `hrtfctl fit` built (crates/hrtf-cli/src/fit.rs) per D-167: renders stimuli in-process (PersonalSettings::build + Renderer, same loop as `hrtfctl render`, stereo layout, upmix settings from the config), level-matches each pair (RMS -26 dBFS, joint peak ceiling -3 dBFS, 10/50 ms fades, test files only), plays via a `Player` trait (`pw-cat --playback` on the current default sink). Fixed deterministic A/B order (seeded), so `--answers` runs are reproducible. A 'same' at T2 keeps the point nearer the default; the synth trial is bank (X) vs bin, only a clear bank win selects bank. Aspects not being fitted keep their current config values during the test and are not written; fitted ones start from the default (not from the current config). Midpoints are rounded to 0.01.
- D-171 (2026-11-08) `fit` writes only to the temp dir ($XDG_RUNTIME_DIR/hrtf-fit, removed at exit), $XDG_STATE_HOME/hrtf-linux/fit-result.json (always, also with --no-save) and, after `y`, hrtf.toml (backup hrtf.toml.bak-fit-YYYYMMDD, UTC date; atomic temp+rename; text merge of the fitted [render] keys only, comments preserved, idempotent). `--reset` rewrites only keys already present. Not done: playback under a real session, a hot reload, objective front/back tasks (v2).
- D-172 (2026-11-08, after Opus review of fit.rs; amends D-170/D-171 and the D-167 procedure) (1) A/B order is random from the clock when interactive (fixed seed only for --answers). A move AWAY from the default must win in BOTH orders: T3 (best vs default) is played twice, AB then BA (the second trial forces the opposite order); any 's', default win or disagreement keeps the default; up to 4 trials per continuous aspect (start screen says "about 10-14"). Simulated: a listener who always answers 1 (or always 2) ends at the defaults for every seed; random answers move a knob in ~21% of aspect runs (tests/position-bias). The T1 and T2 winners are still order-sensitive but only matter if confirmed twice at T3. (2) upmix_synth: bank only if it wins both orders; the screen says bank places mixtures less precisely and costs ~1.85x CPU and that location accuracy is top priority; the aspect is skipped when the config has upmix = false or upmix_mode = "passthrough". (3) `fit` refuses to start when the default sink's node.name equals [node] name (default hrtf.sink): run `hrtfctl off` first. (4) Config edits are verified: unsupported shapes (inline/dotted render, quoted keys, [render.*], [[render]], quoted/duplicate [render], arrays/multi-line values) and any merged text that does not re-parse to "original + exactly the fitted values" abort WITHOUT writing and print the lines for manual pasting. (5) Writes: backup (also for symlinked configs; last 5 `.bak-fit-*` kept), temp file in the target's dir with the original mode, fsync, rename, dir fsync; symlinks are written through to the target; read-only or dangling config -> manual path. (10) Stimuli follow the config as the node reads it: a faithful copy of the node's [hrtf]/[render]/[headphone]/[node] parsing (hrtf-pw is only a dev-dependency, to avoid linking PipeWire into hrtfctl; test `node_view_matches_node_parser` compares them), including room/headphone, sofa path and non-fitted knobs; keys the node would reject are printed as a warning. Not done: K-weighted loudness matching (plain RMS kept).
- D-167 (2026-11-08) Review follow-ups: `scale_itd` re-measures every direction after the transform and errors if |tau' - s tau| > max(3 %, 5 us) (`ItdReport::worst_itd_err_us`; KEMAR worst 3.2 us at 44.1 kHz, 0.1 us at 48/96 kHz, s 0.7/1.3; KEMAR cut to 64 taps passes, 0.19 us); the pinna energy Newton step (`pinna::energy_gain`) errors unless the final relative residual <= 1e-9; `PersonalSettings` Display prints `# invalid: <reason>` instead of keys for invalid values; tests/upmix_v2.rs + bank copy `keep_params_validated` keep the config's synth (bank copy now exercises bank).
