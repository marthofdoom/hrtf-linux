# Personalisation knobs `itd_scale` + `pinna_freq_scale` (D-160..D-165), progress 2026-11-08

Author: Opus agent (tier A for correctness; setup-time only, no audio-thread change). NOT Opus-reviewed yet.

## DONE
- `crates/hrtf-core/src/itd.rs` (new): `scale_itd`, `ItdMeter` (300-1400 Hz xcorr ITD, Newton-refined), Thiran-4 far-ear shift, `ItdReport`.
- `crates/hrtf-core/src/pinna.rs`: `PinnaParams::freq_scale` + warp of the detail, shared code; f = 1 path unchanged (verified
  bit-identical vs the pre-refactor file for strength 0/0.3/0.6, all 1420 IRs; scratch test, removed).
- `crates/hrtf-core/src/personal.rs` (new): `PersonalSettings` {pinna_strength, pinna_smooth_oct, itd_scale, pinna_freq_scale},
  `new` (validating), `validate`, `set/get(key)`, `KEYS`, `is_identity`, `pinna()`, `from_pinna`, `Display` (TOML lines),
  `build(&raw, rate) -> Hrtf`. `lib.rs`: `Hrtf::from_raw_personal`, `prepare_personal`, `PrepareReport::itd`; `from_raw_with`
  delegates (unchanged behaviour).
- hrtf-pw: `[render] itd_scale`, `pinna_freq_scale` parsed (`NodeConfig::itd_scale`, `pinna.freq_scale`, `personal()`), range errors
  via `PersonalSettings::validate`; prepare via `prepare_personal`; log line; status JSON `itd_scale`, `pinna_freq_scale`.
  Tests: `personal_keys`, template test extended (every documented personal key parses).
- hrtfctl: `--itd-scale`, `--pinna-freq-scale` on render/bench/info (`Args::personal`, `PERSONAL_FLAGS`); `itd_line`; info prints
  the TOML lines + both transform lines; usage text.
- `config/hrtf.toml` comments; `docs/USING.md` section; `docs/DESIGN-personalise.md` "Built API"; DECISIONS D-160..D-165.
- Tests `crates/hrtf-core/tests/personal.rs` (7): gates below.

## Gates (numbers)
- Defaults bit-identical: `PersonalSettings::default().build` == `prepare` (IRs, EQ), fingerprints auto/relocate/5.1/7.1 equal
  (0xad5fde8858db7d71 / 0x3e07a8041255e40e / 0x19fab2585701dd11 / 0x85edc1c04ed4057b); each knob changes them. Existing goldens untouched.
- Suites: `cargo test --release -p hrtf-core -p hrtf-cli` + `-p hrtf-pw --lib`: 179 passed / 0 failed; fmt clean; clippy -D warnings clean.
- ITD: ratio = s within <= 0.30 of the +-3 %/5 us tolerance, 14 directions x s 0.7/0.8/1.2/1.3 (az 90: 700.1 -> 490.2/560.2/840.1/910.0 us);
  48 kHz composites within 2.6 %; spectrum (1/6 oct, 0.1-20 kHz) <= 0.017 dB; ILD 0.000 dB; median plane bit-identical; near ear
  bit-identical; lead trim native 16 and 48 kHz 18 unchanged; pre-arrival energy > 3 samples before (lead+shift) <= -60.4 dB;
  HF precursor 1-2 samples at <= -45.8 dB (allpass dispersion, D-161); advance head drop <= -73.9 dB.
- Notch: 8265 Hz -> x0.789/0.859/1.144/1.202/1.252 at f 0.8/0.85/1.15/1.2/1.25 (composite 0.790/0.859/1.138/1.200/1.250);
  ILD 0.000 dB (710 dirs); ITD drift <= 7.9 us; onset <= 1 sample.
- Level D-016 (bounds of tests/levels.rs, DAR sweep): itd 0.8/1.2, f 1.2 all bounds held; f 0.85 all held EXCEPT the stereo-upmix
  4 kHz octave -3.94/-4.17 vs +-4.0 (KEMAR -3.42/-3.64): printed as a known exceed (D-165a), not gated. Pink <= 0.06 dB, DAR <= -0.37 dB.
- Latency: `latency_samples` unchanged; 48 kHz trim unchanged except f = 1.25 (18 -> 17: +1 sample = 21 us, D-165b).
- CPU B=128 (host load ~5, two runs, % of one core, stereo upmix independent noise): default 2.13-2.18, itd 1.3 2.18-2.23,
  itd 0.7 2.22-2.26, f 0.8 2.25-2.26, itd 1.3 + f 1.25 2.37-2.40. IR at 48 kHz 821 -> 904-911 (itd), 1146-1150 (f).
- Build time per trial (`PersonalSettings::build`): identity 125-138 ms, itd 176-206, f 422-440, all 470-536 ms (pinna ~275).
- Location gate (tools/location_baseline.sh SYSTEMS=upmix_on, B=128, scratch binary; gate vs a fresh default run of this tree).
  The metric's templates are UNMODIFIED KEMAR, so any knob != 1 reads as a shift by construction. Class means gc (deg) / SD (dB):

  | class | default | itd 1.2 | itd 0.8 | f 1.15 | f 0.85 |
  |---|---|---|---|---|---|
  | 1 pan | 8.7 / 1.74 | 11.4 / 1.86 | 22.1 / 1.66 | 18.1 / 3.44 | 22.2 / 3.91 |
  | 2 proxy | 66.7 / 5.28 | 68.5 / 5.27 | 65.2 / 5.28 | 69.0 / 5.44 | 62.3 / 6.28 |
  | 3 binaural | 21.6 / 1.31 | 21.6 / 1.31 | 21.6 / 1.31 | 10.5 / 0.95 | 28.4 / 1.54 |
  | 4 matrix | 68.7 / 4.41 | 71.2 / 4.40 | 60.3 / 4.48 | 71.9 / 4.70 | 65.8 / 4.68 |
  | 5 mix | 32.2 / 4.44 | 35.0 / 4.50 | 39.0 / 4.58 | 65.0 / 4.71 | 46.3 / 4.89 |
  | 6 moving | 16.8 / 2.33 | 19.3 / 2.49 | 21.2 / 2.23 | 19.7 / 2.86 | 22.1 / 3.00 |
  | 7 v2 | 48.6 / 11.32 | 47.1 / 11.39 | 50.8 / 11.23 | 48.6 / 11.49 | 49.0 / 11.63 |

  Gate failures vs default: itd 1.2 = 20 (pans placed 5-10 deg further out, as a bigger head should), itd 0.8 = 43 (template
  matches pans at elevation/rear: el 15.7, FB 0.13), f 1.15 = 92, f 0.85 = 101 (spectral cues no longer match KEMAR: SD +1.7-2.2 dB,
  elevation errors). Note: the default tree vs the stored 2026-11-03 (pre-v2) baseline already shows 10 FAILs on UHJ/DPL2 items
  (upmix v2 passthrough, D-035), independent of this work. Raw results were in the scratchpad only (not kept).

## IN PROGRESS
- nothing.

## NOT STARTED / open
- Opus review of src/itd.rs (estimator, far-ear anchoring, Thiran choice, head/tail handling), the pinna.rs warp, personal.rs, plumbing.
- Decide D-165a (f < ~0.87 exceeds the 4 kHz-octave coloration bound) and D-165b (f = 1.25 +21 us) with the owner.
- Faster trials for `hrtfctl fit` if needed: cache the pinna stage per (strength, freq_scale), apply itd on top (~35 ms).
- Listening: none done. `hrtfctl fit` itself (crates/hrtf-cli/src/fit.rs) is a later step.
