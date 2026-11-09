# Room model: objective numbers (2026-11-03, D-114)

Externalisation cannot be measured numerically: there is no validated objective externalisation model. The numbers below
show only that the room adds the intended amount of reflected energy and interaural decorrelation, at neutral level, and
leaves kept content alone. Tool: `tools/room_metrics.py` (renders from the location runs, B=128, upmix auto); full table
`metrics_table.md`, JSON `metrics.json`.

Exact DRR (pink-weighted impulse renders, relocate mode, LF split off; room part = on - g_d off exactly):
light DRR +11.3..+12.4 dB (design 12), early/late (0-50 / 50-250 ms) +11.0..+11.9 dB; medium DRR +5.7..+6.5 dB (design 6),
early/late +5.9..+6.3 dB; direct sound -0.27 dB (light) / -0.97 dB (medium) = the level compensation (D-111). Room L/R
level for lateral pans +1.4..+1.6 dB toward the source side (reflections fed from each ear), 0 for centre.

Pan cp_lin az 0/30/60/90 (relocated): level change +0.01..-0.07 dB; 1/3-oct change max 1.0-1.5 dB (light) / 1.8-2.1 dB
(medium), mostly the 125-1000 Hz comb of the earliest reflections and -0.7 dB at 8 kHz (damping) at medium; IACC broadband
1.00/0.87/0.73/0.74 -> 0.94/0.79/0.66/0.67 (light) -> 0.80/0.60/0.55/0.53 (medium); per octave the drop is largest at
500 Hz-1 kHz (e.g. az 0: 1.00 -> 0.91/0.83 light, 0.61/0.50 medium) and small above 4 kHz (0.95-0.98).
Kept binaural `bin_az+60_el+0`: level 0.00 dB, spectrum 0.00 dB, IACC 0.722 unchanged (room skips kept content).
Median-plane `bin_az+0_el+0` (L == R, relocated per D-036): gets the room (IACC 1.00 -> 0.96 / 0.88, level -0.08 / -0.34 dB).
`mix_bursts_bin160_over_pan0`: +0.05 / +0.06 dB, IACC 0.43 -> 0.40 / 0.32. `move_pan_sweep` IACC ~0.06 (moving; low by
construction of the metric), `move_bin_circle` almost unchanged (mostly kept).
