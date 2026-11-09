# Room model: location-fidelity gate (2026-11-03, D-114)

Runs: `SYSTEMS=upmix_on TAG=_room_<r> EXTRA_RENDER_ARGS="--room <r>" tools/location_baseline.sh DIR target/room-work/hrtfctl 128`
for r = off | light | medium, same frozen binary (this tree), B=128. Gate = `tools/location_eval.py gate` of room ON vs room OFF
(gate_light.txt, gate_medium.txt); tables: location_report.md; per-item JSON: upmix_on_room_*.json.

## Brief's criteria: PASS
- Class 1 `pan_cp_lin` (11 items, az -90..+90): gc 0.0 deg for off, light and medium on every item (gate <= ~2 deg).
  SD to the ideal 0.1-0.4 -> 0.6-1.2 (light) -> 0.9-1.7 dB (medium): the reflections' comb in the identified transfer.
- Class 3 binaural, kept (lateral/rear, 15 items): bit-identical cues (SD, ILD, IACC unchanged to 0.01): the room never
  touches kept content (D-110).

## Gate failures (light 7, medium 18): all on RELOCATED content, all a metric artefact of reflections
The metric identifies the source->ear transfer over 186 ms Welch frames (N = 8192 @ 44.1 kHz), so coherent reflections at
3-120 ms are folded into the "direct" cues (combed ILD / spectrum, lower IACC) and the 710-direction template match moves.
It has no precedence effect. By construction the direct sound itself is unchanged: the room sits downstream of classify/
direction estimation (no feedback), and the output is exactly `g_d x (room-off HRTF branch) + reflections + kept + LF`
(tests/room.rs `room_adds_no_latency`: on == g_d x off to 1e-8 re peak until the first reflection).
- light: pan_cp_sin_az+75 / pan_lin_az+60 gc 10 -> 15 (one 5-deg template step), proxy_az+150 11 -> 22,
  proxy_oal_basic_az+150 85 -> 90, mix_bin120_bin-60_amb/binB 5 -> 25, mix_pan-60_dpl2rear_amb 35.5 -> 49.9, v2_panlo_binhi SD.
- medium adds: pan_lin_az+30/+75 5 -> 10/15, uhj_az+45 10 -> 47.7 (matrix, D-036 informative), mix_pan45_bin150_amb/pan
  5 -> 47.7, mix_pan-30_pan60_amb/panB 31.5 -> 76.1 (+FB flip), move_bin_circle 1.8 -> 8.6 (its median-plane part is relocated, D-036).
- Class means (gc): 1_pan 8.7 / 8.7 / 9.2; 3_binaural 21.6 / 21.6 / 17.4 (median-plane L==R items, relocated per D-036, move:
  bin_az+180_el+40 130 -> 50 at medium); 5_mix 32.2 / 27.9 / ...; see location_report.md.
Reading: the room does not move the direct sound, but the steady-state ear-signal cues of relocated noise DO change with
reflections, and for mixtures/weak-cue items the template estimate is fragile. Whether listeners hear any shift (precedence
says the direct sound dominates for reflections >= 3 ms) is a listening question. A precedence-aware (time-windowed) variant of
the metric was NOT built (would change location_eval.py's estimator; out of this brief's scope).
