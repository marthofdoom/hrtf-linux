# pinna_strength (timbre fix, D-130+) — progress (CHECKPOINT, paused by owner 2026-11-03)

Default `pinna_strength = 1.0` skips the transform entirely: bit-identical to the tree before the option.

## DONE
- `crates/hrtf-core/src/pinna.rs`: `PinnaParams {strength, smooth_oct}`, `scale_pinna()`, `PinnaReport`.
  Per IR (every direction/ear), native rate, nf = next_pow2(8N): log-domain fractional-octave envelope E
  (window symmetric in log f, shrinks near Nyquist), D = ln|H| - E, correction ln|G| = (s-1) w(f) D with
  w: 0 below 2.5 kHz -> 1 above 5 kHz -> 0 again 16..20 kHz (off the anti-alias edge: filling it boosted
  pre-onset noise and broke the lead trim); cepstral lifter 0.5->1.0 ms (without it the correction rings
  for the IR's whole length, tail -55 dB at 4N); per-IR energy restored exactly by c*w (Newton): broadband
  ILD unchanged; H' = H*G with G minimum phase == the brief's "keep excess phase, swap min-phase part";
  output cut where every IR's tail < -100 dB (IR lengthens: KEMAR 512 -> 580/604/627/652 for s=.75/.5/.25/0).
- Applied in `Hrtf::from_raw_with` / `prepare_with` BEFORE the DF curve (which is measured on the native set),
  so DF EQ + calibration follow the transformed set. Deviation from the brief ("after resampling"):
  transform at native rate then exact band-limited resample; equivalent, keeps the curve's rate-independence.
- Plumbing: `[render] pinna_strength` / `pinna_smooth_oct` in hrtf-pw config (validated, loud range errors,
  test `pinna_keys`), node uses `prepare_with`, logs load time + pinna line, status JSON fields
  `pinna_strength` / `pinna_smooth_oct`. CLI `hrtfctl render|bench --pinna-strength S --pinna-smooth-oct O`
  (+ usage text, `pinna:` report line).
- Default smooth_oct = 1.5 (range 0.1..3). Measured: 0.5 oct leaves the KEMAR 6-10 kHz notch almost intact
  (it is ~1 oct wide, the envelope follows it); 1.5-2 oct needed.
- Tests `crates/hrtf-core/tests/pinna.rs` (all green, see below).

## GATES measured (scratch copy, see "how to run")
1. s=1 bit-identical: prepared set + EQ FIR identical; fingerprints auto/relocate B=128, 5.1, 7.1 equal to
   default; existing goldens (tests/room.rs, upmix_v2) green. s=0.5 changes output.
2. Onset (10 % of peak) identical, lead trim 18 -> 18 samples (48 k), broadband ILD change 0.000 dB,
   broadband xcorr change <= 0.61 sample. LF ITD (<1.5 kHz xcorr) grows outward: s=0.75 <= 5 us,
   s=0.5 <= 8.8 us, s=0 <= 12.2 us (az 135: 401 -> 413 us; az 90 698 -> 709). Az 0/180/median: 0.
   Test bound 15 us. NOT "exactly unchanged": min-phase G has its own LF group delay. Tried LF phase
   cancellation: pre-onset energy above -60 dB trim -> +17 samples latency; rejected (needs D-132).
3. Frontal composite (HRIR*DF EQ) az 0, 6.3-9 kHz notch / 12.7-14.3 kHz hump: s=1 -13.5/+6.9,
   0.6 -7.8/+6.2, 0.3 -4.6/+5.4, 0 -3.8/+4.2 dB (monotonic, test). timbre_probe az 30/60 with final code
   NOT re-run (earlier version, s=0.3 oct 2: az0 -3/-3/-3/-1, far ear head shadow kept ~-12 dB flat).
4. Level D-016, all layouts x standard shapes within tests/levels.rs bounds for s=0.5 and 0; pink
   within 0.04 dB; DAR sweep worst -0.34 dB (bound 0.5).
5. Location gate: NOT STARTED.
6. Data-only change, process() untouched, latency_samples equal. IR longer: 48 k ir_len 821 -> 1057 at s=0
   (+2 partitions at B=128 -> conv CPU up ~25 %): bench NOT run. Load time of the transform 260-330 ms on
   this host (load ~58), whole prepare not timed separately.
- fmt clean (my files), clippy -D warnings clean, `cargo test --release -p hrtf-core` all green,
  hrtf-cli + hrtf-pw --lib green — all in the scratch copy.

## IMPORTANT: live tree is shared
Another agent (evidence/edge-fix-progress.md) is editing crates/hrtf-core/src/spatial.rs IN PROGRESS: on the
live tree stereo-upmix fingerprints and the stereo-on pink level (+1.7 dB) change from run to run. My gates
were run in /tmp/hlp = backup /var/tmp/hrtf-linux-backup-2026-11-04.tar.gz + only my files. Do not run
`cargo fmt` on the whole live workspace (would touch their file); I used rustfmt on my files only.

## IN PROGRESS / NOT STARTED (next steps in order)
1. Re-run `python3 tools/timbre_probe.py --hrtfctl target/release/hrtfctl --extra "--pinna-strength S"`
   for S=1,0.6,0.3 (az 0/30/60) with the final code; record.
2. `hrtfctl bench` with and without `--pinna-strength 0.5` (partition count / CPU); decide whether to cap the
   IR growth (e.g. tail bound relative to the pair, or shorter lifter) if the CPU gate fails.
3. Location gate: tools/location_baseline.sh + python3 tools/location_eval.py gate, s=1 and s=0.5.
4. Listening material (evidence/listen/timbre/, tools/listen_timbre.sh), docs/USING.md section,
   config/hrtf.toml commented keys, DECISIONS D-130 (option + native-rate placement), D-131 (smooth_oct 1.5,
   lifter, top fade, energy normalisation), D-132 (ITD residual accepted?), D-133 (recommended value).
5. Opus review of pinna.rs + plumbing.

## How to run
    cd /tmp/hlp   # or the live tree once spatial.rs is stable
    cargo test --release -p hrtf-core --test pinna -- --nocapture
    target/release/hrtfctl render --layout stereo --pinna-strength 0.5 in.wav out.wav   # prints a 'pinna:' line
    python3 tools/timbre_probe.py --hrtfctl target/release/hrtfctl --extra "--pinna-strength 0.5"
Node: `[render] pinna_strength = 0.5` in hrtf.toml, restart the node (no hot reload). Owner binaries in
~/.local/bin are untouched: run tools/install.sh to get the option.

## UPDATE 2026-11-08 (finished by the coordinator; the pinna agent was stopped and not resumed)
- timbre_probe re-run on the final code (backup tree copy, shipped upmix): 8 kHz notch straight ahead s=1/0.6/0.3 = -13/-7/-4 dB; az 30 near ear -9/-5/-2, far ear -19/-13/-9; 13-14 kHz hump +6/+7 barely moves.
- Location gate s=0.5 vs 1.0 (B=128, upmix on): pan azimuths unchanged; SD to the unmodified-KEMAR ideal 0.38 -> 1.5-1.9 dB at the sides; 13 items differ, all spectral-cue dependent (mixtures, reverb, matrix, rear proxy).
- Bench (stereo upmix, mean % of one core, loaded host): B=128 2.2 / 2.3 / 2.3 for s=1 / 0.5 / 0; B=256 1.37 / 1.45 / 1.44. ~+5 %.
- ITD shift accepted for s>=0.5 (D-132). Listening files: evidence/listen/timbre/ + tools/listen_timbre.sh. Docs: docs/USING.md, config/hrtf.toml comments, D-130..D-133.
- STILL OPEN: Opus review of pinna.rs; owner picks the default by ear; install requires tools/install.sh AFTER the crackle fix lands (the live tree is being edited).
