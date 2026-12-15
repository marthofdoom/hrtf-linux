# Performance & quality gates
Reference: 48 kHz, quantum 128 and 256 (and 64 if stable), 7.1 in → stereo out, single core, release build.

| Gate | Target (to be confirmed at M1 by measurement) |
|---|---|
| Added latency | ≤ 1 quantum (convolution block); upmix adds 0 |
| CPU (7.1, q=256) | < 3% of one modern core; stereo-upmix path comparable |
| Audio-thread allocations/locks | 0 (verified: counting allocator in tests, `cargo test`) |
| Deadline misses (xruns) | 0 over 1 h at q=128 under game load |
| Quality | Null test vs reference direct-form convolution of same HRIRs: < -120 dB residual relative to output peak (= dBFS at a 0 dBFS-peak output; D-013) (f32 limit); no HRIR truncation |
| Frequency response | Documented; no unintended coloration vs. HRIR set (sweep measurement in `evidence/`) |

M1 status (2026-11-02, `evidence/m1-2026-11-02.md`): latency 0 samples algorithmic, PASS; CPU 7.1@256 0.19%, PASS; allocations 0, PASS;
null -130.9…-133.5 dB re peak, PASS; xruns → M2; frequency response OPEN. Benchmarks currently come from `hrtfctl bench` (per-block
timing, mean/p99/max). Criterion benches are not written yet.

Method: criterion benches in `crates/hrtf-core/benches`; `pw-top` for real xrun/CPU; loopback latency via `pw-cat` impulse test. Results go in `evidence/` with date.

Round 2 status (2026-11-02, `evidence/m2prep-2026-11-02.md`): latency 0 samples algorithmic + trimmed HRIR onset, PASS;
CPU 7.1@256 0.33 % (round 1 0.18 %; +DF EQ stage + f64 hand-over), PASS; stereo upmix 1.74/1.01/0.67 % at B=64/128/256
(was 1.13/0.58/0.36); upmix worst-case bound (HRTF stage only) 2.78 % @64, + EQ stage ≈ 3.2 % (over a 3 % budget at B=64 only);
allocations 0 incl. NaN/Inf/overflow/reset paths, PASS; core null -129…-134 dB re peak, PASS; whole path (HRIR+EQ) -119.6…-123.8 dB
(gate -115, D-022); frequency response documented (1/3-oct diffuse/frontal before/after EQ in evidence), PASS.
Level gate (new, D-016): decorrelated pink within 0.1 dB of plain playback for fixed layouts, 0.5 dB upmix; rate spread ≤ 0.1 dB fixed.
Subnormal input without FTZ/DAZ costs +30-50 %; with `rt::enable_ftz_daz` it is free.

D-017 update (2026-11-02, DF EQ LF cap 20 -> 24 dB; EQ FIR 5784 -> 9175 taps, 72 partitions at B=128; Ryzen 7 5800X, `hrtfctl bench`, supersedes the CPU figures
in the Round 2 paragraph above): CPU 7.1 B=256 0.38 % (was 0.33), 7.1 B=64/128 1.12/0.62 %; stereo upmix (independent noise) 2.01/1.10/0.73 % at B=64/128/256
(was 1.74/1.01/0.67); panned single source 1.36/0.75/0.55 %; stereo no-upmix 0.80/0.41/0.28 %. Upmix worst-case bound (39-src HRTF stage only, EQ stage not
included) 2.89/1.61/1.04 % at B=64/128/256; adding the EQ stage (about +0.3-0.4 % at B=64, estimated from the independent-noise delta) puts the true worst case at
roughly 3.2-3.3 % at B=64 (over the 3 % budget at B=64 only, as before); B=128/256 well under. All other gates unchanged and passing (tests incl. whole-path null).

Round 3 (2026-11-02, `evidence/round3-2026-11-02.md`; onset rule, smoothstep pan, equal-level surround calibration, `as_chunks`
MAC kernels): CPU A/B against the same tree with those audio-path changes reverted, interleaved (host load average ~32/16
threads, so absolute figures are inflated 2.5-3x and NOT used for the gate): new/base 0.98-1.03 for every config, i.e. no
measurable change; the quiet-machine D-017 figures above stand (7.1 B=256 0.38 %; stereo upmix 2.01/1.10/0.73 % at
B=64/128/256; worst case ≈ 3.2-3.3 % at B=64). Even under that load 7.1 B=256 measured 0.89 % (< 3 %, PASS). Latency 0 samples
algorithmic (unchanged), allocations 0, core null -129.1…-134.1 dB re peak (unchanged). Gate changes (all tightenings, D-031/
D-032): click leakage -25 -> -100 dB on the clean metric; new weighted moving-pan spurious gate -51/-46.5/-41 dB; new
equalised-diffuse flatness gate (D-034). Re-bench on an idle host before release.

M2 status (2026-11-03, `evidence/m2-2026-11-02.md`, live node on PipeWire 1.4.2, isolated test graph):
added latency 0 samples at quanta that are multiples of B (128/256/1024 measured; B - gcd(q, B) otherwise, q = 64 -> 64), PASS;
node output bit-exact vs `hrtfctl render` (stereo upmix, 7.1, clicks) at q = 256/1024 and up to harness drops at q = 64/128, PASS;
bypass bit-exact stereo passthrough, PASS; RT allocations 0 incl. engine swaps (tests/engine.rs), PASS;
CPU (live, stereo upmix, wall clock on a loaded non-RT host): 3.6 % @128, 2.2 % @256 DSP/period, process 4.6 % / 2.7 % of a core
(offline 1.01 % @128) — inflated by preemption, re-measure on an idle machine with RT scheduling;
xruns: NOT TESTABLE here — PipeWire runs without RT scheduling and the host was at load 30-38; 600 s soak ERR 516 @128 / ~8 @256,
comparable to PipeWire's own pw-loopback baseline under the same load (`tools/m2_xrun_baseline.sh`). Gate open.

Upmix v2 Stage 1 (2026-11-03, D-035; host at load ~31/16 cores, so interleaved A/B of `hrtfctl bench --seconds 2`, 3 pairs,
medians, absolute figures inflated ~1.7x and NOT used for the gate): new/old 1.00-1.02 on every common config (stereo upmix
independent noise 3.48/2.05/1.25 % vs 3.43/2.01/1.22 % at B=64/128/256); scaled to the quiet-machine figures ≈ 2.03/1.12/0.75 %,
inside the < 3 % budget. New row "stereo upmix (time-offset source, v2 keep path)": 3.00/1.74/1.09 % (loaded host), below the
independent-noise row (the keep path adds no FFT; the kept share is not fed to the grid). Latency: 0 samples algorithmic,
unchanged (`tests/latency.rs`); kept content is delayed by the LF split's direct-branch delay (4 samples at 48 kHz, 5 at
44.1 kHz), exactly like the LF branch. Allocations 0 incl. keep path and passthrough mode (`tests/alloc.rs`). Re-bench idle.

Upmix v2 Stage 1.1 (2026-11-03, D-070; host at load ~32/16 cores, interleaved A/B of `hrtfctl bench --seconds 2` vs the Stage 1
binary, 3 pairs, medians; evidence/upmix-v2-stage1.1/cpu_ab_*): upmix rows new/old 1.014-1.029 (independent noise 3.58/2.12/1.30 %
vs 3.50/2.09/1.27 % at B=64/128/256; time-offset source 3.14/1.80/1.15 vs 3.07/1.75/1.13 %), controls (mono, upmix off) 0.97-1.02,
i.e. within ~2 % noise; scaled to the quiet-machine figures ≈ 2.07/1.14/0.77 %, inside the < 3 % budget. The classifier adds
per-bin smoothed |L|²/|R|² state and one broadband range (all bins) to the per-band sums; no FFT, no allocation (`tests/alloc.rs`),
0 added latency (`tests/latency.rs`).
Upmix v2 Stage 1.2 (2026-11-03, D-080/D-081; host at load ~32/16 cores, interleaved A/B of `hrtfctl bench --seconds 2` vs the
Stage 1.1 binary, 3 pairs, medians; evidence/upmix-v2-stage1.2/cpu_ab_*): upmix rows new/old 1.02-1.05 (independent noise
3.70/2.16/1.34 % vs 3.63/2.10/1.30 % at B=64/128/256), controls (mono, upmix off, 5.1, 7.1) 0.98-1.03 (noise ~±3 %); scaled to
the quiet-machine figures ≈ 2.1/1.17/0.79 %, inside the < 3 % budget. Added per range: Σ(Im C)², two Σ P·P_hist sums and their
squares, per-bin history copy; no FFT, no allocation (`tests/alloc.rs`), 0 added latency (`tests/latency.rs`).
Upmix v2 Stage 1.3 (2026-11-08, D-180..D-185; host load ~4-5/16 cores, interleaved
A/B of `hrtfctl bench --seconds 2` vs the pre-Stage-1.3 binary, 3 pairs, medians; evidence/stage13/cpu_ab_*): upmix rows
new/old 1.03-1.04 / 1.05-1.06 / 1.05-1.06 at B=64/128/256 (independent noise 3.71/2.25/1.40 % vs 3.60/2.13/1.33 %), controls
(mono, upmix off, 5.1, 7.1) 0.98-1.05 (noise); scaled to the quiet-machine figures ≈ 2.2/1.23/0.83 %, inside the < 3 % budget.
Added (Auto only): the raw-mute window `mute_window` (two 4th-order low-passes, ~30 flops per sample pair), per range a
1 kHz low-band sum and a few diagnostics writes; no FFT, no allocation (`tests/alloc.rs`), 0 added latency (`tests/latency.rs`).
Upmix v2 Stage 1.4 slow raw mute (2026-11-09, D-195; host load ~5/16 cores, interleaved A/B of `hrtfctl bench --seconds 2`
vs the pre-D-195 binary, 3 pairs, medians; evidence/speech/cpu_ab_*): upmix rows new/old 0.997-1.022, controls 0.96-1.03
(noise). Added (Auto only, and since D-198 only with the opt-in `keep_slow_mute`): one 2nd-order low-pass per channel on the
800 Hz low band plus chunk sums (~25 flops per sample pair); no FFT, no allocation, 0 added latency.
Room model (2026-11-03, D-110..D-114, OPTIONAL, default off; host at load ~60/16 cores, interleaved A/B of `hrtfctl bench
--seconds 2 --room off|medium`, 3 pairs, medians; evidence/room/cpu_ab.md): medium (42 taps/ear + 3 one-poles per ear) adds
+0.12..+0.20 % of one core at every block and layout on the loaded host (stereo upmix independent noise 2.19 -> 2.33 % at B=128),
control row ±0.05 %; a per-sample cost, so ≈ 0.06-0.1 % on a quiet host: inside the 0.3 % target. Room off = old code path,
bit-identical (golden fingerprints, `tests/room.rs`). Two extra 2B-point inverse FFTs per block only with room on AND the upmix
keep path active. No allocation (`tests/alloc.rs`), 0 added latency (`tests/room.rs`).

Upmix synthesis `bank` (D-140, OPT-IN, 2026-11-08; `hrtfctl bench --upmix-synth bank` vs the shipped binary, interleaved x3,
medians, host load ~4.4, evidence/edge-fix-wip/cpu_ab_bench.txt): stereo upmix independent noise 3.66/2.15/1.34 % ->
6.76/3.94/2.51 % at B=64/128/256 (1.83-1.87x), panned single source 1.05-1.11x, time-offset (keep path) 1.31-1.37x. Cost =
causal band bank (8 bands x 2 ch, f64 biquads), one 2B FFT per active grid feed + 2 ambience + 2 kept, and every active feed is
a full-range spectrum in the MAC. B=64 exceeds the 3 % budget even scaled to quiet-host figures (~3.7 %): use B >= 128 with
`bank`. Default `bin` unchanged (bit-identical). Allocations 0 (tests/bank_alloc.rs), added latency 0.
Upmix synthesis `xfade` (D-200..D-205, DEFAULT since 2026-11-09; `hrtfctl bench --seconds 2 --upmix-synth bin|xfade`, same
binary, interleaved x3, medians, host load ~5/16, evidence/crackle3/cpu_ab_bench.txt): stereo upmix independent noise
3.71/2.24/1.41 % -> 4.49/2.82/1.82 % at B=64/128/256 (1.21/1.26/1.29x), panned single source 1.07/1.09/1.15x, time-offset
(keep path) 1.07/1.07/1.10x, controls (mono, upmix off) 0.98-1.005. Scaled to the quiet-host figures ≈ 2.7/1.55/1.07 %:
inside the < 3 % budget at B=64. No extra FFT (the crossfade ramp is computed in the spectrum); cost = three per-bin
coefficient sets per frame and a grid MAC volume ~2x on dense content (a frame carries three blocks' gains); junction match
B multiply-adds per ear. Allocations 0 (`tests/alloc.rs` runs the default), added latency 0 (`tests/latency.rs`). `bin`
(pre-D-200) unchanged and bit-identical when selected.

`layout = "auto"` (D-250..D-256, 2026-12-14; `hrtfctl bench --seconds 2`, same binary, 3 runs, medians, host load ~5/16, so
absolute figures are inflated ~1.7x as in the rows above; evidence/auto/cpu_bench.txt). Mean % of one core at B=64 / 128:
stereo content 4.35 / 2.69 (the stereo upmix row itself: 4.34 / 2.64, i.e. +0-2 %: an 8-channel peak scan); 5.1 content
2.64 / 1.39 (fixed 5.1: 2.64 / 1.39); 7.1 content 3.02 / 1.59 (fixed 7.1: 3.05 / 1.56). Steady states run ONE engine: the
other is parked (reset, not run) and idle fixed sources are skipped. Transition worst case, measured by holding both
crossfades half way with noise on all 8 channels (stereo engine on dense content + 9 fixed sources + two EQ stages; a real
transition is 40 ms of this, then <= 0.75 s with the stereo engine running on silence): 7.62 / 4.48 % mean, p99 8.77 / 5.32.
Owner cap (2026-12-14): <= 5 % of any one core and <= 16 % of one core over all threads. All DSP is on the one data-loop
thread. B=128 (the owner's block): every steady state and the held worst case are under 5 % mean on this loaded host;
**the p99 of the held worst case is 5.32 %, i.e. single blocks exceed the 5 % cap during a transition** (40 ms, then the
stereo engine's tail) on this loaded host; the mean stays under it.
B=64 is over in the worst case (and the plain stereo upmix alone is 4.3 % there): use B >= 128 with `auto`.
Live node (isolated PipeWire, quantum 2048, no RT, 20 s noise, two runs at host load 3 / 6; evidence/auto/results.txt):
process CPU stereo node 3.28 / 5.00 %, auto + stereo content 3.44 / 5.17 %, auto + 5.1 1.94 / 1.94 %, auto + 7.1 2.28 /
2.50 % (fixed 7.1: 2.22 / 2.17 %): the stereo path sits at the cap when the host is loaded, with or without auto (+0.2).
Memory: RSS 44.9 MB (stereo node 43.8, fixed 7.1 node 27.4): the stereo engine plus 12 fixed HRIR pairs, one more EQ stage
and 14 block buffers. Allocations 0 incl. every transition (`tests/alloc.rs`), added latency 0 (`tests/auto.rs`).
