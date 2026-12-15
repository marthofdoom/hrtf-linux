# Design (draft 2026-11-02; M1 as-built notes and findings at the end)

## Gaming first (owner, 2026-11-02)
A gaming renderer, not a music one. Localization accuracy beats tonal polish (ITD/ILD, front/back and elevation cues intact;
footsteps/shots/reloads stay sharp, no smear or pre-ringing beyond the HRIR itself). Latency is the top constraint (A/V and input
sync); leave CPU headroom for the game. Stereo game mixes are mostly panned object-like sounds plus ambience/music, so the upmix
favours a stable, precise direct-source estimate (no jitter, wandering, pumping or band-by-band flipping) over wide decorrelated
ambience, and a sound's perceived direction must not jump between blocks. Real 5.1/7.1 game output is the highest-quality path:
it stays an exact, null-tested convolution.

## Signal path
input (mono/stereo/5.1/7.1) → [upmix/analysis if stereo/mono] → per-source HRTF placement → L/R sum → output.
Surround input skips analysis: each channel convolves with the HRIR pair at its fixed angle (FL ±30°, FC 0°, SL ±90°, RL ±150°; LFE bypass/mixed to both ears at reduced level — D-003).

## Convolution core (`conv`)
Partitioned FFT convolution (overlap-save), full-length HRIRs resampled once to the graph rate. Uniform partitions equal to the
PipeWire quantum give latency = quantum; a non-uniform (small head, larger tail) scheme is the fallback if CPU budget demands.
Frequency-domain accumulation: sum all virtual sources per ear BEFORE the inverse FFT (2 IFFTs per block regardless of source count).
SIMD (AVX2/AVX-512 via runtime dispatch) in the complex multiply-accumulate; zero allocation in `process`.

## Low-latency upmix (`spatial`) — the novel part
Goal: stereo → a set of virtual sources with directions, with NO extra latency beyond the convolution block.
Approach to prototype (offline first, M1): do the analysis in the SAME STFT domain as the convolution partitions.
Per frequency band: estimate azimuth from inter-channel level difference (+ phase/coherence), split direct vs ambient by coherence,
and fold the resulting per-band gains/HRTF-interpolation into the frequency-domain multiply, so no separate analysis window delays the signal path.
Analysis may use a longer smoothing horizon (state carried across blocks) without adding output delay; only causal smoothing.
Open questions (resolve by measurement, record in DECISIONS): band count; HRTF interpolation (nearest vs. magnitude/ITD-aware blend, KEMAR grid is sparse);
how much front/back disambiguation stereo can carry (default: stereo content is placed in front hemisphere, ambience wraps).

## HRTF data (`sofa`)
Load MIT KEMAR SOFA at setup (own minimal reader or `libmysofa` FFI — D-005). Normalise level; preserve ITD in the impulse responses (no minimum-phase conversion unless measured as neutral).

## PipeWire integration (`hrtf-pw`) — M2 as built (2026-11-02)
Native node (D-004 closed, D-023..D-027). Binary `hrtf-pw` (`crates/hrtf-pw/src/main.rs`, the only PipeWire/`unsafe` code);
everything else is PipeWire-free library code with unit tests (`crates/hrtf-pw/src/*.rs`, `tests/engine.rs`).

* **Shape** (as PipeWire's module-loopback): capture stream `hrtf.sink` (`media.class = Audio/Sink`, description
  "HRTF Spatial Audio", F32 planar, channels/positions from `[node] layout`, rate left to the graph) + playback stream
  `hrtf.sink.output` (`Stream/Output/Audio`, F32P stereo FL FR, `stream.dont-remix`). Same `node.group` (one driver) and
  `node.link-group` (WirePlumber never links the output back into the sink). Playback is connected first with `TRIGGER`; the
  capture stream (`ASYNC`) only calls `trigger_process(playback)`; the playback process dequeues the newest capture buffer and
  renders into its own buffer in the same cycle: measured 0 samples added vs the sink monitor (D-023). Output target:
  session manager / `none` (tests) / a node name / `@previous` (the sink that was default before `hrtfctl on`).
  `priority.session = 1`: the sink never becomes default by itself.
* **Layout capture** (`chmap.rs`): the negotiated (channels, positions) become a plan: exact / reordered by POSITION
  (any order: ALSA 7.1 FL FR RL RR FC LFE SL SR, 5.1 with SL/SR or RL/RR) / index based (unlabelled positions, LOUD) /
  fold to stereo (quad, 3.0, >8 ch, known speakers that are not 5.1/7.1: by position, centre -3 dB, LFE dropped, LOUD).
  Never silent. The sink advertises one fixed layout (stereo = main path); a client with another layout is converted by
  its own PipeWire adapter before it reaches us, so a 7.1 game needs a second instance with `layout = "7.1"` (the optional
  virtual surround device, D-006) — never channel-mix stereo up to 7.1 in front of the upmix.
  `layout = "auto"` (D-250, `hrtf_core::auto`, docs/SURROUND.md) is the one-node alternative: a 7.1 sink whose CONTENT selects
  the stereo upmix (only FL/FR sound; bit-identical to the stereo node), 5.1 or 7.1; switching rules in D-251.
* **Block adaption** (`adapter.rs`, D-024): core block B fixed (default 128). Quantum q a multiple of B: the core runs q/B
  times on the PipeWire buffers, 0 added latency. Otherwise a preallocated FIFO adds P = B - gcd(q, B) samples (q = 64:
  64 = 1.33 ms; q = 100: 124), the minimum for constant latency; P is logged loudly and reported in `status`
  (`adapter_latency_samples`, `latency_ms`). A quantum change re-primes the FIFO (drops < B pending samples; nothing when
  both quanta are multiples of B). Bigger than `max_quantum` (8192, PipeWire's limit): muted + counted.
* **Engine swap** (`engine.rs`, `rt.rs`, `mailbox.rs`): one `Engine` (renderer + plan + dry path + adapter + fade) per
  negotiated format, built on the `hrtf-setup` thread (HRIR prepared once per rate and cached; build ≈ 190 ms at
  48 kHz), every buffer pre-touched, handed to the RT thread through a single-slot atomic mailbox; the old engine goes
  back through a second mailbox and is freed on the setup thread (never on the RT thread). Every format change bumps a
  generation; until the matching engine arrives the RT thread passes the first two channels through (mono duplicated),
  counted as `transitional` and logged once per second. New engines start dry and crossfade to wet over `fade_ms`.
* **Bypass** = the plain-playback downmix of `Layout::downmix` (the D-016 level reference): stereo bit-exact passthrough,
  mono to both ears, 5.1/7.1 BS.775 (LFE dropped — the reference has no LFE either). It runs time-aligned with the wet path
  (same FIFO), the core keeps running while bypassed (state warm: switching back is seamless) and toggles crossfade linearly
  over `fade_ms` (10 ms); both end points are exact copies. No gain change in steady state.
* **Faults**: `internal` or `malformed` > 0 in the core's counters = fatal: bypass latched until `reset` (control socket)
  or a format change; logged as ERROR. Non-finite input / overflow are handled inside the core (zeroed, counted, WARN
  logged by the monitor) and do NOT trigger bypass (bypass would pass them to the device). The bypass path zeroes NaN/Inf too.
  FTZ/DAZ (`hrtf_core::rt::enable_ftz_daz`) is asserted at the top of every RT cycle (two instructions).
* **Rate / format changes**: rebuild off-thread as above. If the graph clock rate differs from the negotiated rate the
  monitor logs a WARN and asks for renegotiation at the graph rate (`update_params`). NOT verified live (changing the graph
  rate needs the global clock settings, off limits on the owner's system).
* **Logging**: only the 1 s monitor timer on the main loop logs (deltas of RT counters, core fault counters, latency changes);
  the RT path only does relaxed atomic stores/increments. stderr → journal under systemd.
* **Control** (`control.rs`, D-025): Unix socket `$XDG_RUNTIME_DIR/hrtf-linux/<node.name>.sock`, one line per connection:
  `ping`, `status` (flat JSON), `bypass on|off|toggle`, `reset`. `hrtfctl status|bypass` use it.
* **Leases / per-launch enable** (D-050, `lease.rs`, `hrtfctl run` in `crates/hrtf-cli/src/run.rs`): `lease` on the control
  socket answers `ok lease` and the connection stays open; each open one is a counted lease (non-RT thread each, max 64), ended
  by close or peer death (a SIGKILLed wrapper's socket is closed by the kernel). `status` has `leases` and `exit_when_idle_s`
  (0 = flag not given). `--exit-when-idle[=SECS]` (default `[node] idle_grace_s` = 5): on the 1 s timer the node exits cleanly
  when it has had 0 leases AND no foreign stream linked to its capture ports continuously for SECS (D-060, D-090; RT cycles say
  nothing about use; links come from a registry listener on the main loop; a link that outlives 10 min of lease-less time no longer defers the exit). The idle clock starts only once an engine is built (cap 60 s), so a slow HRIR prepare is
  not idleness; granularity is the 1 s tick. A node started without the flag (`hrtfctl on`) is never stopped by leases.
  `hrtfctl run [--profile P] [--name N] [--] cmd...`: if no node answers, starts one with `systemd-run --user --collect --unit
  hrtf-linux-<pid> [-E HRTF_LINUX_DATA/XDG_CONFIG_HOME if set] -- hrtf-pw --exit-when-idle --target ""` (target ignored, D-062/D-091; fallback: detached direct spawn logging to
  `$XDG_STATE_HOME/hrtf-linux/node.log`; the default sink is never read or changed), waits up to ~10 s until an engine is built, takes a lease, runs cmd as a child with
  `PIPEWIRE_NODE=PULSE_SINK=<name>` (child only), forwards SIGHUP/SIGINT/SIGTERM, returns its exit code (128+n for signals, not re-raised;
  spawn failure = exit 1; Ctrl-C reaches the child twice: process group + forwarding), then closes its own copy of the lease (the child inherited the socket, D-061/D-092: the lease lives while any descendant holds it; under pressure-vessel probably only hrtfctl's copy does). Failure to start/ready/lease = loud stderr WARNING and the command
  runs WITHOUT hrtf and without the env hint (a failed start never blocks the game; a node that dies later can leave unmovable streams silent, D-090/D-092). `--profile P` selects
  `$XDG_CONFIG_HOME/hrtf-linux/profiles/P.toml` as the node's `--config` (only when `run` starts the node). Env fallbacks:
  `HRTF_LINUX_OFF=1` (plain run), `HRTF_LINUX_PROFILE`, `HRTF_LINUX_NAME`; flags win.
* **CPU accounting**: two vDSO `clock_gettime` reads per cycle (`[node] measure`), `dsp_load_pct` (last second) and
  `dsp_load_avg_pct` = DSP time / cycle period.

### Requests to hrtf-core (not done in M2; handled in hrtf-pw)
1. `Renderer::process` takes exactly B frames. A `process_partial(n <= B)` (or an internal FIFO with reported latency) would
   let the node avoid its own FIFO copy, but cannot remove the P = B - gcd(q, B) latency of a block convolution; the real fix
   for q < B is a core built with B = q (`block = 64`), which the owner may choose (CPU cost in PERFORMANCE).
2. A `Renderer::fatal()` that excludes the handled non-finite-input/overflow counts: `fault()` mixes them today, so the node
   reads `Faults::internal`/`malformed` directly (and cannot see a `SharedFir2` EQ fault that is not also counted as
   `internal`; check whether that can happen).
3. The stereo upmix is block-adaptive, so its output depends on where a stream starts within the B grid (the fixed
   5.1/7.1/upmix-off paths are LTI and do not). Not a node bug: with q % B != 0 the integration test searches the block
   phase before nulling (`tools/m2_node_test.sh`). Worth knowing for A/B listening.

## Optional: virtual surround device
`config/surround-device.conf`: null-audio-sink advertising 8ch 7.1 (also a 5.1 variant). Apps (games via Proton/SDL/OpenAL) see a surround device and emit discrete
channels, which feed the renderer. Trade-off: apps that cannot do surround get worse stereo downmix choices — hence per-stream routing (M3).

## Routing (M3)
WirePlumber Lua: per-stream rules by `media.role`/`application.name` → spatial or bypass. Config in `config/hrtf.toml`.

## M1 as built (2026-11-02)
Evidence: `evidence/m1-2026-11-02.md` (reproduce with `tools/m1_evidence.sh`). Decisions: D-005, D-009 … D-014.

* **HRIR data (`sofa`)**: `.hrir` produced once by `tools/sofa2hrir.py` (D-005). Loaded in f64, resampled ONCE to the graph rate
  by exact DFT (band-limited) interpolation, 44.1 → 48 kHz: 512 → 839 taps. KEMAR IRs are cut off hard at 512 taps (up to
  -25 dB of an IR's energy sits in its last 32 samples), so the interpolant rings past the end. We keep the whole causal tail;
  cutting at 558 taps would have dropped up to -47.6 dB. One scalar normalisation (frontal energy = 1). No min-phase, no onset
  alignment: ITD is in the IRs.
* **Convolution (`conv`)**: UPOLS, FFT 2B, full-length IRs (P = ceil(839/B): 14/7/4 partitions at B = 64/128/256), per-source FDL,
  frequency-domain accumulation, 2 inverse FFTs per block. Filter spectra are computed in f64 and stored as f32. Split re/im storage. The MAC kernel
  is written as fixed 8-wide chunks; the final LTO binary has packed SSE in it (verified with objdump). AVX2 via `target-cpu=native`
  is about 20-25% faster on MAC-bound loads and is not needed. Zero algorithmic latency (D-009).
* **Layouts (`layout`)**: mono 0°; stereo ±30°; 5.1 ±30/0/LFE/±110 (D-014); 7.1 ±30/0/LFE/±150/±90. Nearest KEMAR measurement
  (all are exact grid points at elevation 0). LFE: 120 Hz 4th-order Butterworth, -6 dB to both ears (D-011).
* **Upmix (`spatial`)**: see the module docs for the model. Per band: smoothed 2x2 covariance → PCA → pan angle, direct fraction,
  anti-phase rejection. Per bin: linear interpolation between band centres; mono direct signal panned between the two bracketing
  virtual sources of a 5° grid (37 KEMAR directions, -90…+90), ambience (x − direct) to ±110° at -3 dB. Gains are applied
  once at FDL entry, so each virtual source is an exact LTI convolution of its feed. Defaults: 8 bands, 20 ms smoothing,
  coupling 0.5, direct exponent 0.5, width 90°. Pan position -> azimuth by the pan image law (D-240, `pan_center` 0.5:
  mild pans stay near the centre, hard pans at ±90°; DESIGN-upmix-v2 §9).

## M1 findings and open questions (honest status)
1. **Upmix is exact for single panned sources**, including transients: a click at any pan comes out as the plain HRIR
   response (pre-echo < -140 dB). That covers the most common gaming case (one dominant panned event).
2. **Time-domain aliasing appears only when per-bin gains are not flat** (mixtures). Worst measured click pre-echo over
   decorrelated -30 dB ambience: -33.7 dB at B=64, -51 dB at B=128, -47 dB at B=256, confined to ≤ B samples before the click
   (≤ 1.3 ms at B=64; probably inside backward masking, but **unverified by listening**). 20 bands were worse (-21…-33 dB);
   that is why the default is 8 bands.
3. **Transient capture**: a loud onset owns its block's band estimates (by design: power-weighted smoothing = fast attack),
   so background in that block is re-panned toward it (-11…-16 dB re the click), and for about τ·ln(click/background power) afterwards
   (≈ 40 ms for a click 9 dB over the background per block at B=64) the background stays steered toward the click direction.
   This could be heard as ambience being "pulled" toward shots. It is the precision-vs-pumping trade-off and needs listening.
4. **Fast pans are a per-block gain staircase.** Slow pans (90°/s) are clean (spurious -48…-55 dB, no block-edge clicks), but
   a "flick" (180° in 100 ms) gives block-edge discontinuities (2nd-difference 5–10× the in-block maximum). Remedy for M2:
   render the newest block's feed with both previous and current gains and crossfade in the time domain (≤ 2× MAC for the
   newest partition only), or limit the per-block gain slew. Not done in M1.
5. **KEMAR grid**: 5° horizontal at elevation 0 is dense enough that the upmix uses measured directions only (no HRIR
   interpolation). Panning between neighbours at 5° (ITD step about 40 µs) can give a mild comb only above about 12 kHz at the midpoint.
   Not measured spectrally yet. Elevation is unused (stereo has no elevation cue; all speakers at 0°). The elevation grid
   is sparse (10° steps, 1 point at 90°), which matters for M3+ height channels only.
6. **Front/back**: stereo content is front hemisphere only (by design). Ambience goes to ±110°, so music and ambience wrap to the sides/rear.
   Whether that is pleasant for music is untested and secondary for gaming.
7. **Headroom**: no limiter (D-007). One 7.1 side channel at -6 dBFS peak noise already renders to +0.2 dBFS. The real-time
   node needs a headroom policy (owner decision, M2).
8. **CPU**: every measured config is ≤ 1.1% of one core; 7.1 @ 256 is 0.19% (gate 3%). The theoretical upmix worst case
   (every virtual source full-band) is 3.1% at B=64, the only figure near the gate. Sparse-range FDL tracking keeps real inputs
   at ≤ 1.13%.
9. **Not yet done**: frequency-response documentation (PERFORMANCE gate), listening tests, real-graph latency/xruns (M2),
   criterion benches (the `hrtfctl bench` table is used instead), host quantum ≠ B buffering.
10. **KEMAR licence**: the SOFA file's `License` attribute says "No license provided, ask the author for permission". D-002
    calls KEMAR permissive; the owner should confirm redistribution terms before shipping the data.

## Round 2 (M2-prep, 2026-11-02): level neutrality
Evidence: `evidence/m2prep-2026-11-02.md`; decisions D-016 … D-022. Signal path now:
input → finite guard → [stereo: LR4 250 Hz split; LP L→left/R→right ear] → HRTF engine (calibrated HRIR partitions;
fixed speakers or upmix) → f64 hand-over → diffuse-field EQ FIR (one per ear) → + LF direct + LFE → output guard.
* Levels: decorrelated pink matches plain playback to ≤ 0.03 dB for every layout and is rate independent (≤ 0.015 dB
  across 44.1/48/96 kHz for fixed layouts). Other signals deviate by the HRTF's direction-dependent spectrum (cue, not error).
* Latency: 0 algorithmic; acoustic onset = HRIR onset after trimming 18 samples (0.375 ms) of common lead (D-020).
* Upmix level: total power within -0.38…+0.08 dB over DAR -100…+100 dB (D-021); smoothing does not duck (≤ 0.02 dB).
* Robustness: non-finite input zeroed + counted (`Renderer::faults()`), overflow → zero block + state reset, `reset()`,
  FTZ/DAZ helper `rt::enable_ftz_daz` for the host's RT thread init.
* Known costs/regressions (review): upmix click-over-ambience leakage and moving-pan spurious worse than M1 (D-022);
  stereo-upmix CPU at B=64 2.01 % (was 1.13 % before the DF EQ; 1.74 % with the 20 dB EQ cap); DF EQ (24 dB LF cap, D-017) makes the IR effectively ~10 k taps (9175-tap EQ + 821, ≈ 208 ms tail, min-phase:
  energy front-loaded, no pre-ringing).
* Fast pans (M3, item 8): NOT changed this round. Analysis: in OLS every partition's gain switches at the output block
  edge, so the step is the whole response's worth. Options for the owner: (a) consistent per-input-block gains
  ("zero-padded input" = OLA-equivalent: +1 FFT per channel, same MACs) — removes the OLS inconsistency, leaves an
  input-domain step; (b) dual rendering + output crossfade — continuous, ~2x upmix MAC, delays adoption of a click's
  estimate inside the ramp (mis-pans clicks in the first ramp samples of a block); (c) per-band slew limiting — cheap,
  makes fast pans lag. Recommend prototyping (a) and measuring with a metric not tied to output block edges.

## Round 3 (review fixes, 2026-11-02)
Evidence: `evidence/round3-2026-11-02.md`; decisions D-030 … D-034, D-022 corrected. All zero added latency, no limiter/gate,
RT contract unchanged (the onset rule is a few adds and one `log10` per block).
* **Onset rule** (D-030, `spatial::Upmixer::analyse`): a block whose fresh broadband power exceeds the smoothed history by
  > 3 dB is blended toward ONE broadband estimate (fully at 6 dB), so its gains are flat across bins and the onset is not
  aliased into the samples before it (clean leakage ≈ -131 dB at B=64/128/256; was -27/-45/-47). It fires on the click
  block and the next one (whose 2B frame still holds the click); for those ≤ 2 blocks all simultaneous sources take the
  broadband direction. Never fires on broadband stationary content; narrow-band content can trigger it (≤ 3.4 % of blocks
  at B=64). Weak transients (< ~6 dB over the history) are not covered. **Open against D-028** (location fidelity): the
  1-2 block "onset collapse" is a short relocation of simultaneous sources; owner to decide (onset_db = 0 disables).
* **Clean leakage metric** (D-031): the click test's background is silent through the whole click block; gate -100 dB.
* **Smoothstep pan** (D-032): in-cell position μ → μ²(3-2μ) inside the coherence-normalised neighbour pan: no slope kink at
  grid crossings; weighted moving-pan spurious -54/-50/-44 dB (was -45/-44/-42), no level cost. New weighted (200 Hz-12 kHz)
  spurious gate; the flat metric is dominated by the DF EQ's out-of-band lift.
* **Surround balance** (D-033, `Layout::calibration_targets`): every directional 5.1/7.1 speaker at the same level, one
  global scalar keeps decorrelated pink at the BS.775 downmix total; surround-only sounds +2.0/+1.6 dB, front-only
  -1.0/-1.5 dB vs that downmix.
* **Hygiene** (D-034): EQ flatness asserted; LF split delay is 4 samples (was documented as 0); dead `cross` removed; upmix
  level checked at B=64/128/256 (B=64 L/R difference = estimator noise, mirror-symmetric).
* **Fast pans (item 8) still deferred; does round 3 change the picture?** Mostly no. The onset rule does not engage on a
  constant-level pan (no power jump), so it neither fixes nor worsens the per-block gain staircase. The smoothstep
  redistributes each grid cell's gain change: zero step at grid points, up to 1.5x the linear per-block step at mid-cell
  (dm/dμ = 6μ(1-μ)), so the worst block-edge step of a fast pan grows by up to 1.5x at mid-cell while slow pans get cleaner;
  measured flick metrics are unchanged (0.1 s flick spurious -73.4 vs -73.7 dB, d2 ratio 0.66 vs 0.66 at B=64; the d2
  metric stays confounded, see evidence/m2prep-progress.md). The OLS analysis and option (a) (consistent per-input-block
  gains) are unaffected and still recommended; any fix must now also respect D-028.

