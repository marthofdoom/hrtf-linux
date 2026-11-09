# Location-fidelity baseline (D-028), 2026-11-03

What this measures: for stereo test items whose INTENDED source directions are known, where each source's
binaural cues point after rendering. It covers the current stereo upmix (`--upmix on`), the fixed ±30° pair
(`--upmix off`), and plain headphone playback (bypass = the input played unchanged).
Design context: `docs/DESIGN-upmix-v2.md`. Tools: `tools/make_game_stereo_signals.py`, `tools/location_eval.py`,
`tools/hrir_tools.py`, `tools/location_baseline.sh`. Raw results: `evidence/location-baseline-2026-11-03/`
(`*.json` + the full per-item `report.md`).

## Reproduce
```
cargo build --release -p hrtf-cli                    # or build from a frozen copy of the tree
tools/location_baseline.sh /tmp/loc target/release/hrtfctl 128     # ~1 min, offline, never touches PipeWire
tools/location_eval.py gate --baseline evidence/location-baseline-2026-11-03/upmix_on.json \
                            --candidate /tmp/loc/results/upmix_on.json     # exit 1 on regression
```
The binary was built from a snapshot of the tree taken 2026-11-02 23:48 PST. The snapshot was a copy without
`target/`. The md5 of `crates/hrtf-core/src/*.rs` was re-checked after the runs: unchanged, so the numbers describe
the live tree as of that time. That tree already includes the round-3 onset rule (`onset_db` 3, ramp 3) and the
smoothstep grid pan (D-032). Upmix defaults: 8 bands, 20 ms, coupling 0.5, width 90°, ambience ±110°. LF split
250 Hz. Block 128 (default), plus an upmix-on run at block 64. KEMAR at its native 44.1 kHz, so the renderer does
not resample and the metric's templates are the raw measurements.

## Metric (summary; full description in the `tools/location_eval.py` docstring)
1. **Transfer identification.** Every source is independent pink noise. The metric estimates each source's own
   linear transfer to each ear by multi-input Welch cross-spectral estimation, using the dry source signals.
   This is everything coherent with that source, summed the way the ear receives it.
2. **Cues extracted from that transfer:**
   - ITD (300–1400 Hz cross-correlation peak)
   - IACC
   - ILD in 31 ERB bands from 300 Hz to 16 kHz
   - per-ear log spectra in the same bands
3. **Ideal reference** = the KEMAR HRTF at the intended direction × the presentation EQ. The presentation EQ is
   the renderer's own diffuse-field EQ, measured from an impulse rendered with `--layout mono`. The errors are:
   - dITD
   - ILD RMS error
   - SD: per-ear log-spectral distance with the broadband level removed
4. **Perceived-direction proxy:** template match over all 710 KEMAR directions, with weights ITD 50 µs, ILD 2 dB,
   spectrum 3 dB per unit. Reported:
   - great-circle error (gc)
   - lateral and polar angle error (interaural-polar coordinates; polar is only reported for |lateral| ≤ 60°)
   - elevation error
   - front/back flip (FB)
5. **Self-test.** Every static source rendered ideally in Python comes back exact: 106/106, gc 0.0°, SD ≤ 0.02 dB,
   dITD 0. The estimator's floor is therefore the KEMAR grid. Moving sources: bypass of the binaural moving items
   gives mean gc 1° (max 3°), which is the window-averaging floor.
6. **Repeatability.** Seed 2 vs seed 1, upmix on: class means agree within 0.1° on every class except 2_proxy
   (64.1 vs 66.7). There is one item gate failure (`proxy_az+150`, gc 11 → 47). It is an ambiguous rear-proxy
   item, with two near-equal template minima. **Gate on classes 1/3/5/6. Treat 2_proxy items as informative only.**

**Limits.** The metric is a cue-distance model on one generic head, with the same HRTF set used to encode the
binaural items. It is not a validated perceptual model, and it says nothing about externalisation beyond IACC/SD.
For signals with no HRTF cues at all (bypass of amplitude-panned, matrix or proxy content), the "estimated
direction" is just the least-bad template; such sound is heard inside the head. Read those cells as "no valid
spatial cue", not as a location. For bypass, the useful numbers are the SD to the best template (pan class 6.5 dB,
vs 0.8 dB for upmix on) and the flat ITD (0 µs).

## Items (104; intended direction known for every target source)
| class | items | contents |
|---|---|---|
| 1_pan | 46 | 11 azimuths × 3 laws: cp_lin (the law the upmix inverts), cp_sin (constant power, p = sin az), lin (= FAudio/X3DAudio stereo: speakers ±90°, gain linear in angle). Plus OpenAL Soft basic (5), 5.0 pairwise pan downmixed by PipeWire 1.4.2's default matrix (5), distance variants (3) |
| 2_proxy | 14 | rear/elevated sources as the stereo path delivers them: plain panner with an assumed LPF+atten+reverb proxy (7), OpenAL Soft basic (rear = front −3.4 dB, 3), PipeWire downmix of 5.0 rear pans (4) |
| 3_binaural | 19 | KEMAR binaural × presentation EQ: front, side, rear, ±elevation, overhead |
| 4_matrix | 15 | 2-ch UHJ (7 azimuths), Pro Logic II encode of 5.0 pans (7), Dolby Surround mono S (1) |
| 5_mix | 6 items / 12 targets | 2–3 sources of different classes + decorrelated ambience at −10 dB per source; one item is a footstep-like burst train over a steady source |
| 6_moving | 4 | cp_lin sweep −90° → +90°; binaural circle; binaural 30° → 150°; UHJ circle (6 s each, 0.3 s windows) |

## Baseline, block 128 (target sources; mean over items)
| class | system | n | gc ° | lat ° | pol ° | el ° | FB | SD dB | abs dITD µs | ILD dB |
|---|---|---|---|---|---|---|---|---|---|---|
| 1_pan | bypass | 46 | (54.6) | (30.0) | – | – | – | 7.19 | 418 | 10.4 |
| 1_pan | **upmix on** | 46 | **8.7** | 8.7 | 5.0 | 0.0 | 0.02 | 1.74 | 63 | 2.2 |
| 1_pan | upmix off | 46 | 30.4 | 25.3 | 7.0 | 2.4 | 0.02 | 3.90 | 234 | 4.6 |
| 2_proxy | bypass | 14 | (64.6) | (20.6) | – | – | (0.43) | 7.06 | 316 | 9.0 |
| 2_proxy | upmix on | 14 | 66.7 | 16.8 | 105.0 | 15.7 | 0.43 | 5.22 | 159 | 5.6 |
| 2_proxy | upmix off | 14 | 76.9 | 18.4 | 86.9 | 12.9 | 0.50 | 5.76 | 176 | 5.6 |
| 3_binaural | **bypass** | 19 | **0.0** | 0.0 | 0.0 | 0.0 | 0.00 | 0.01 | 0 | 0.0 |
| 3_binaural | **upmix on** | 19 | **37.1** | 9.2 | 41.8 | 13.2 | **0.16** | 4.16 | 111 | 3.4 |
| 3_binaural | upmix off | 19 | 25.8 | 7.8 | 19.5 | 10.0 | 0.16 | 4.43 | 38 | 4.5 |
| 4_matrix | bypass | 15 | (66.8) | (29.8) | – | – | – | 6.37 | 337 | 8.6 |
| 4_matrix | upmix on | 15 | 47.9 | 28.0 | 62.9 | 25.3 | 0.13 | 4.29 | 241 | 5.4 |
| 4_matrix | upmix off | 15 | 52.5 | 23.1 | 52.1 | 28.0 | 0.07 | 4.47 | 220 | 5.5 |
| 5_mix | bypass | 12 | 34.1 | 19.0 | 26.1 | 24.2 | 0.00 | 3.26 | 237 | 3.5 |
| 5_mix | upmix on | 12 | 32.2 | 14.7 | 35.7 | 15.8 | **0.25** | 4.39 | 158 | 6.3 |
| 5_mix | upmix off | 12 | 32.4 | 21.1 | 9.8 | 11.7 | 0.08 | 4.65 | 212 | 6.4 |
| 6_moving | bypass | 4 | 31.5 | 18.1 | 28.0 | 22.0 | 0.03 | 3.29 | 230 | 3.7 |
| 6_moving | upmix on | 4 | 23.9 | 10.3 | 29.6 | 8.1 | 0.11 | 3.58 | 92 | 4.3 |
| 6_moving | upmix off | 4 | 32.9 | 21.8 | 21.1 | 9.0 | 0.10 | 4.91 | 183 | 6.7 |

Bypass rows in parentheses are content with no HRTF cue: in-head; the "direction" is only the least-bad template
(see Limits). In 5_mix and 6_moving, bypass is exact for the binaural sources and in-head for the rest.

Block 64 (upmix on): same as block 128 within 0.3° except 3_binaural gc 39.1 / FB 0.21 and 5_mix gc 33.1.

**Ambience** (decorrelated L/R beds in the mixtures). Mean IACC, mean |ILD|:
| system | mean IACC | mean |ILD| |
|---|---|---|
| bypass | 0.02 | 40 dB (one ear each) |
| upmix on | 0.48 | 7.5 dB |
| upmix off | 0.86 | 8.2 dB |

With the upmix on, the beds come out at ±102…140° with 0–60° elevation by template.

## Reading: where does the current upmix move content?
1. **Amplitude-panned stereo, cp_lin law: exact.** gc 0° at every azimuth, SD ≤ 0.4 dB. This holds alone, in the
   distance variants, and for the moving sweep (mean gc 1°, max 4°). The current upmix does its designed job.
2. **Other pan laws: systematic lateral overshoot.** The inverse law (θ = 90°·(1 − 4φ/π)) assumes cp_lin. Measured:
   - cp_sin: +5…+20° outward (30 → 45, 60 → 80)
   - lin/X3DAudio: +5…+10°
   - OpenAL basic: +15…+20°
   - 5.0 → PipeWire downmix: **+30…+60°**. FL-only content (intended 30°) goes to 90°. PL II front L/R: same, 30 → 90.

   "Provably amplitude-panned" fixes the class, not the azimuth: hard left means 90° for X3DAudio and OpenAL
   stereo, but 30° for a 5.1 downmix or a music mix. The intended azimuth is undecidable from the signal. This is
   an owner decision (pan-law/width profile), see the design doc.
3. **Binaural game output: the upmix moves it, often badly.** Lateral angles survive roughly (lat error 9°), but:
   - rear sources are pulled toward the side/front: 180° → 0° (front, FB flip); 120° → 75° (FB); 150° → 102°, el 30
   - elevation is flattened: overhead (0, 90) → (0, 0); (45, −30) → (50, 10)
   - lateral angles grow by 10–20° (30 → 50, 60 → 70)

   Plain headphone playback is exact for this class, so **the upmix is strictly worse than bypass for binaural
   content**: the D-028 violation the owner suspected. The moving binaural circle has mean gc 33°, max 149°, and
   20 % of windows front/back flipped (bypass: 1°/3°/0 %).
4. **The fixed ±30° pair (upmix off) preserves binaural cues better than the upmix** (gc 26° vs 37°, rear 180°
   correct, ITD error 38 µs vs 111 µs). It is still double-HRTF:
   - SD 4.4 dB vs ideal
   - 30° → 25°, 90° → 102°/el 30
   - (32, 40) → (144, 50) flipped
5. **Matrix content (UHJ, PL II, Dolby Surround): no system localises it.** gc 48–67°.
   - The upmix places UHJ/PL II rear sources at the side (±102°, el 30).
   - PL II surrounds at ±110° come out at ±102° (gc 31°, the best case).
   - UHJ front (0°) → (150, 80).

   Not decoding matrix content is a fidelity loss only for matrix-encoded games, which are rare today
   (see the research in the design doc).
6. **Rear proxies and OpenAL/PipeWire rear content: information-limited for every system.** Stereo of this kind
   carries no rear cue (OpenAL: −3.4 dB only; X3DAudio/PipeWire: none). All systems map 180° to the front or
   overhead (FB flip rate 0.43–0.50). Bypass is no better. This class cannot be fixed by any stereo decoder; only
   the game's own binaural/surround output can carry it.
7. **Mixtures: new failure modes from the shared estimate.**
   - A UHJ rear source next to a +30° pan drags the pan source to (132, −30): gc 100, FB.
   - Two pans (−30°, +60°) collapse toward each other: 0° and 30°, gc 31 each.
   - A −60° pan next to a PL II rear source gets an FB flip.
   - Binaural sources in mixtures: 120° → 85° FB (bypass exact).
   - The burst train at 160° stays near its place (150, el 10) and does not drag the centre source (0°, gc 0).
     With the onset rule this single case looks fine; the background-capture case is not tested by this item
     (bursts sit in a different direction from a louder steady source).

   Front/back flip rate in mixtures: upmix on 0.25 vs bypass 0.00.
8. **Ambience is moved and correlated.**
   - The decorrelated L/R bed (bypass IACC 0.02, one ear each) becomes IACC 0.48 at about ±110° with spurious
     elevation.
   - Upmix off makes it IACC 0.86 (near-centre, since ±30° HRTFs are coherent below ~1.5 kHz).
   - Whether "ambience at ±110°" is acceptable is a listening question. By the metric it is a relocation of
     content that had no direction.

**Net:** the current upmix is right for exactly one thing, amplitude-panned stereo with the cp_lin law, and close
(5–20°) for other laws. It violates D-028 for binaural content (rear → front, elevation lost), for matrix content,
in mixtures (sources dragged across the median plane), and for ambience. Bypass is exact for binaural content and
in-head for everything else.

## Not measured / open
- Listening: none. Every number here is a cue-distance model.
- Different-HRTF binaural content: a game using its own HRTF set, not KEMAR. Bypass would then not be "exact" for
  the metric, which is KEMAR-templated.
- Background capture by onsets in the SAME direction family. Transient pre-echo (covered by the existing
  `tests/upmix.rs` gates, not here).
- 48 kHz: the runs used KEMAR's native 44.1 kHz. Block 64 was checked. Block 256: not run.
