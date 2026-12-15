# Upmix v2 Stage 1.4: speech / dialogue in game stereo (D-195..D-198) — progress log, 2026-11-09

Brief: check the real behaviour for speech (Stage 1.3 limit 17), build a realistic speech test set, fix classification so
centred / panned voices (+ reverb / bed) are relocated while KEMAR-binaural voices stay kept (D-028, fail toward kept). All
existing gates unchanged. Tier A (Opus-authored): `crates/hrtf-core/src/spatial.rs` (`SlowMute`, `mute_window` feed,
`classify` band rule + target), new `crates/hrtf-core/tests/upmix_v2_speech.rs` (+ `tests/data/speech_pre.txt`). The
synthesis was not touched (the crackle work is separate). Pre-change tree + binary: /tmp/hlg/speech/pre (scratch, removed).

## Research (web + measurement)
- Speech cues (sources: Kanedera/Hermansky/Arai 1998 and the syllabic-rate literature: modulation energy 2-8 Hz, peak ~4 Hz;
  Schreiner 2003 modulation-spectrum voicing; spectral centroid / roll-off for voiced vs unvoiced): they identify speech,
  not whether it is amplitude-panned or binaural, so none is used as a classifier input (D-197 (3)).
- Panned vs binaural (per-bin ILD / IPD consistency): measured on the speech set, the across-bin delay fit does not separate
  (KEMAR interaural phase is far from linear above ~1.5 kHz: binaural az 90 consistency 0.68-0.73, hard pan + reverb
  0.62-0.87); an onset-weighted real share is unsafe (narrowband harmonics: lateral IPD wraps to ~0 at 1/ITD), D-197.
- What does separate: the direct sound leads its reverb. While a syllable rises, a hard pan's quiet channel holds only the
  lagging reverb; a far ear is a short filter of the near ear (ILD constant through the rise). Onset-weighted low-band
  dominance: KEMAR binaural <= 13.0 dB (worst over 710 directions, voices / pink syllables / narrowband, dry and DRR +6/0),
  hard pans + reverb 17-37 dB where the DRR is >= +6 dB or there is pre-delay (research sims: evidence/speech/research/).
- Finding: Stage 1.3's pink-noise "speech-like" signal under-states the problem; with harmonic voices the reverb of a
  sustained harmonic is a coherent random-phase component, and hard pans + reverb were kept 0.35-0.80 with ~70 flips / 2.4 s.

## DONE
- Speech synthesiser + scene sets (D-196) in tests/upmix_v2_speech.rs; probes `probe_speech_{pans,pan_reverb,binaural}`,
  `probe_trace`, `probe_dump`, `probe_kemar_slow_margin`; gated `speech_pans_relocated`, `speech_pan_reverb_relocated`,
  `speech_binaural_kept`, `kemar_slow_mute_never_fires`.
- D-195 slow raw mute (constants and tuning record in DECISIONS / spatial.rs docs).
- Gates: workspace tests 237 passed / 0 failed / 29 ignored (release); clippy -D warnings, fmt clean. Location gate B =
  64/128/256 vs the pre binary: 0 failures, every render bit-identical (location_gate.txt). CPU A/B upmix 0.997-1.022
  (cpu_ab_summary.txt). Alloc / latency / level tests green (classification only; no level path touched).

## Results (kept share of the direct voice, B = 64 / 128 / 256; pre -> post; evidence/speech/pre_*, post_*)
| scenes | pre | post |
|---|---|---|
| (a)+(b) centred / panned dry voices, 2 speakers, 10 pans | 0.000 | 0.000 (unchanged) |
| Cp 0 / 30 + reverb (24 cells each) | 0.02-0.04 | unchanged |
| Cp 60 + reverb | 0.095 / 0.099 / 0.058 | 0.082 / 0.084 / 0.050 |
| lin 75 + reverb | 0.222 / 0.207 / 0.130 | 0.089 / 0.081 / 0.054 |
| x3d 90 + reverb | 0.390 / 0.391 / 0.349 (max 0.76) | 0.151 / 0.131 / 0.110 |
| f0 210 hard pans + reverb (8 cells) | 0.58 / 0.80 / 0.80 (x3d) | 0.09 / 0.22 / 0.31 (x3d) |
| hard pans over a bed / + reverb + bed | 0.03-0.16 | <= 0.016 |
| flips (x3d 90 + reverb) | 68-74 / 2.4 s | 36-37 |
| binaural voices (198 cells) | lateral dry >= 0.95; + reverb DRR 0 0.44-0.87 | bit-identical |

## NOT DONE / OPEN
- Opus review of the D-195 diff (spatial.rs `SlowMute`, `mute_window` feed, classify band rule; tests).
- DESIGN §7 limits 19-20: hard pans + reverb at DRR <= 0 without pre-delay (0.2-0.4), same-position ERs at 0 ms
  (0.14-0.76), the f0 210 voice + diffuse reverb at DRR +6 (0.26-0.70); binaural voices + reverb at DRR 0 relocated
  (0.44-0.87 kept, rear sources then land in front: pre-existing limit 5, D-028), near-median binaural voices 0.03-0.5.
  Candidate for the binaural side: onset-weighted KEEP evidence (rising frames are direct-dominated). Not tried here.
- Real game dialogue (recorded) not tested; listening is the owner's (via `hrtfctl fit` rules, no ad-hoc asks).

## r2 (Opus review r1 of D-195, D-198): slow raw mute made OPT-IN
- Confirmed regression: a binaural burst on the voice's side during a hard-panned voice + reverb was relocated (kept
  0.00-0.03 vs 0.6-0.9 with the slow mute off; rear az 120 lands in front). Gated scene added:
  `binaural_burst_during_hard_panned_voice_kept` (it fails with the opt-in mode on: verified 0.000 vs 0.846/0.909).
- Five concurrency detectors tried (DECISIONS D-198 for the numbers): each either lost the D-195 gains or did not pass the
  scene. No block-level cue found that separates a same-side binaural sound from the voice's own reverb.
- Decision (D-028 first, fail toward kept): `UpmixParams::keep_slow_mute`, default false. Default = Stage 1.3 classifier
  exactly: `default_matches_pre_d195` (every speech cell equals the pre table), location reports at B = 64/128/256
  identical to the r1 run, which was bit-identical to the pre binary (location_gate_d198.txt; the pre binary itself was
  removed with the scratch). Opt-in numbers above (Results table) unchanged; tests run the D-195 sets with it on.
- Review items: (b) `kemar_narrowband_slow_mute_margin` gated (550/680/850 Hz, 363 directions: worst 13.0 dB, no verdict);
  (c) rising-filter comment corrected, per-chunk powf hoisted; (d) DECISIONS / DESIGN §7 limit 19 / ROADMAP updated.
- CPU: default path skips the slow-mute work; bench vs the earlier pre runs 0.93-1.02 (not interleaved,
  cpu_d198_vs_pre.txt).
- OPEN: a concurrency detector before the slow mute can be a default; whether to expose it as a config option (owner /
  coordinator); re-review of D-198.

