# Room CPU A/B (2026-11-03)

`hrtfctl bench --seconds 2 --room off|medium`, interleaved off/medium, 3 pairs, medians of mean ns/block. Host load average ~60
(16 cores; loaded, so absolute % are inflated ~2x vs a quiet host and NOT a gate; the delta is the room's cost). Raw: bench_*.txt.

| config | B | off % core | medium % core | delta % core | ratio |
|---|---|---|---|---|---|
| 5.1 | 64 | 2.60 | 2.78 | +0.18 | 1.070 |
| 5.1 | 128 | 1.37 | 1.52 | +0.15 | 1.106 |
| 5.1 | 256 | 0.77 | 0.89 | +0.12 | 1.158 |
| 7.1 | 64 | 2.99 | 3.16 | +0.17 | 1.057 |
| 7.1 | 128 | 1.58 | 1.70 | +0.13 | 1.080 |
| 7.1 | 256 | 0.88 | 1.00 | +0.12 | 1.140 |
| 7.1 subnormal input, FTZ/DAZ on | 64 | 2.93 | 3.12 | +0.19 | 1.064 |
| 7.1 subnormal input, FTZ/DAZ on | 128 | 1.57 | 1.73 | +0.15 | 1.098 |
| 7.1 subnormal input, FTZ/DAZ on | 256 | 0.89 | 1.01 | +0.13 | 1.141 |
| 7.1 subnormal input, no FTZ/DAZ | 64 | 3.87 | 4.09 | +0.22 | 1.056 |
| 7.1 subnormal input, no FTZ/DAZ | 128 | 2.07 | 2.27 | +0.20 | 1.098 |
| 7.1 subnormal input, no FTZ/DAZ | 256 | 1.15 | 1.48 | +0.32 | 1.281 |
| mono | 64 | 1.86 | 1.96 | +0.10 | 1.054 |
| mono | 128 | 0.93 | 1.09 | +0.17 | 1.179 |
| mono | 256 | 0.52 | 0.63 | +0.12 | 1.228 |
| stereo (upmix off) | 64 | 2.09 | 2.29 | +0.20 | 1.093 |
| stereo (upmix off) | 128 | 1.09 | 1.21 | +0.12 | 1.110 |
| stereo (upmix off) | 256 | 0.63 | 0.76 | +0.13 | 1.211 |
| stereo upmix (independent L/R noise) | 64 | 3.69 | 3.83 | +0.14 | 1.039 |
| stereo upmix (independent L/R noise) | 128 | 2.19 | 2.33 | +0.14 | 1.064 |
| stereo upmix (independent L/R noise) | 256 | 1.35 | 1.48 | +0.13 | 1.094 |
| stereo upmix (panned single source) | 64 | 3.02 | 3.20 | +0.18 | 1.061 |
| stereo upmix (panned single source) | 128 | 1.71 | 1.87 | +0.15 | 1.089 |
| stereo upmix (panned single source) | 256 | 1.08 | 1.20 | +0.12 | 1.106 |
| stereo upmix (time-offset source, v2 keep path) | 64 | 3.23 | 3.38 | +0.15 | 1.046 |
| stereo upmix (time-offset source, v2 keep path) | 128 | 1.84 | 2.02 | +0.18 | 1.099 |
| stereo upmix (time-offset source, v2 keep path) | 256 | 1.19 | 1.33 | +0.13 | 1.111 |
| stereo upmix subnormal input, FTZ/DAZ on | 64 | 2.50 | 2.67 | +0.17 | 1.066 |
| stereo upmix subnormal input, FTZ/DAZ on | 128 | 1.38 | 1.50 | +0.12 | 1.088 |
| stereo upmix subnormal input, FTZ/DAZ on | 256 | 0.86 | 0.98 | +0.12 | 1.137 |
| stereo upmix subnormal input, no FTZ/DAZ | 64 | 3.31 | 3.51 | +0.20 | 1.060 |
| stereo upmix subnormal input, no FTZ/DAZ | 128 | 1.88 | 2.07 | +0.18 | 1.098 |
| stereo upmix subnormal input, no FTZ/DAZ | 256 | 1.20 | 1.48 | +0.28 | 1.235 |
| upmix worst-case bound (39-src conv) | 64 | 6.97 | 7.02 | +0.05 | 1.008 |
| upmix worst-case bound (39-src conv) | 128 | 3.80 | 3.83 | +0.04 | 1.009 |
| upmix worst-case bound (39-src conv) | 256 | 2.22 | 2.26 | +0.03 | 1.016 |

Control row: "upmix worst-case bound (39-src conv)" does not run the renderer (no room), so its ±0.05 % is the A/B noise floor.
