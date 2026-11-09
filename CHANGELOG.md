# Changelog

## 0.1.0-pre.1 (pre-release, 2026-11-08)

First pre-release. Personal use only: it bundles the MIT KEMAR dummy-head data, which has no stated licence (D-015).

### What it is
A low-latency stereo/surround to binaural (HRTF) renderer for PipeWire on Linux, aimed at games. A native PipeWire node
(`hrtf-pw`) renders a virtual sink, `hrtf.sink`; `hrtfctl` controls it. Per-game enable via a Steam launch option.

### Added
- DSP core (`hrtf-core`): partitioned FFT convolution with full-length HRIRs, diffuse-field EQ, level-neutral calibration (no limiter or gate),
  zero algorithmic latency beyond one block, no allocation on the audio path.
- Stereo upmix with location-preserving classification (D-028): amplitude-panned content is placed with the HRTF; content that is not provably
  panned (for example binaural game output) is passed through untouched. 5.1/7.1 input is rendered exactly.
- Native PipeWire node with block adaption, runtime bypass, fault-to-bypass, lifecycle hardening and exit-when-idle.
- `hrtfctl`: `run` (Steam launch wrapper with leases and auto-exit), `on|off|toggle|status|bypass`, `routing print`, offline `render|nulltest|bench|levels|info`.
- WirePlumber per-stream routing rules (optional), installer `tools/install.sh`, first-use guide `docs/USING.md`, end-to-end fake-game test.
- Optional room model and open/closed headphone preset (parked, off by default, D-115).
- Calibration script `hrtfctl fit` (optometry style, aspect by aspect: head size, pinna size, pinna detail, crackle-free mode; D-101, D-167, D-172) that writes the chosen values to `[render]` only after you confirm, with a backup and diff.
- Personal-fit knobs, all default 1.0 = unchanged: `itd_scale` (head size), `pinna_freq_scale` (pinna size), `pinna_strength` (softens KEMAR's deep 6-10 kHz pinna notch that makes dry sounds hollow), `pinna_smooth_oct`.
- Opt-in `upmix_synth = "bank"`: removes the block-boundary crackle on dense music (edge ratio 3.7-9.6 -> 0.9-1.0) at ~1.85x upmix CPU and worse placement of mixtures; default `bin` is unchanged (D-140..D-142).
- `tools/release.sh`, `tools/install.sh`, `tools/rt-boost.sh`, diagnostic probes (`edge_probe.py`, `timbre_probe.py`, `location_eval.py`).

### Known issues (see docs/DECISIONS.md and CLAUDE.md for the full list)
- **Crackle on dense music** from a block-boundary step in the adaptive upmix path (default `bin`). Use `upmix_synth = "bank"` (opt-in, B>=128) or `upmix = false` (fixed virtual speakers, no exact placement). A better synthesis is research (D-142).
- Dry sounds can sound hollow or muffled from KEMAR's pinna notch near 6 to 10 kHz: lower `pinna_strength` (0.6 is a starting point) or run `hrtfctl fit`.
- Hard-panned sounds with reverb or early reflections are often passed through unprocessed (bypass-like), so the HRTF benefit is lost for them.
- Median-plane binaural content (straight ahead, behind, overhead) is relocated to the front; matrix-encoded stereo (UHJ, Pro Logic) is not decoded.
- Not verified: real Steam pressure-vessel fd passthrough of the lease, long-run xrun soak on an idle machine, any controlled listening test, `hrtfctl fit` with real playback.
- KEMAR data has no stated licence: replace with an open dataset (HUTUBS is a candidate) before any public release.
