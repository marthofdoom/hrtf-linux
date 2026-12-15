# Changelog

## 0.1.0-pre.2 (pre-release, 2026-12-14)
- Auto mode: a surround channel pair that merely stops being an exact copy of the fronts must do so for 50 ms before it counts as surround, so a single graph hiccup no longer switches a stereo game to 5.1 (D-258).
- Automatic input detection, `[node] layout = "auto"` (D-250..D-256, opt-in; the shipped default stays `stereo`): the sink is
  7.1, so a game can choose 5.1 or 7.1 (XAudio2 titles take the device's 8 channels), and the renderer decides from the signal:
  only FL/FR -> the stereo upmix (bit-identical to `layout = "stereo"`), 5.1 content -> 5.1 (surrounds at +-110 deg), 7.1 ->
  7.1. Promotion is immediate and click-free (the surround onset is never delayed; the fronts crossfade over 40 ms), demotion
  only in silence (stream gone, or 60 s without surround content), exact-copy surrounds count as stereo. `hrtfctl status`
  shows `layout_mode` / `detected`, the tray header `- input 5.1 surround` and the tray icon (blue stereo upmix, green + `5`, purple + `7`;
  magenta + `3D` reserved for true spatial, not produced; D-257); `hrtfctl render --layout auto` (2, 6 or 8 channel file)
  prints the detection timeline; `hrtfctl bench` has auto rows. `tools/install.sh` prints the one-line config change and
  never makes it. New: `hrtf_core::auto`, `crates/hrtf-core/tests/auto.rs`, `evidence/auto/`. See docs/SURROUND.md.
- Stereo upmix pan image law (D-240..D-243): a MILD left/right level pan is now placed about half as far off centre
  (3.3 instead of 6.6 deg per dB: 5 dB -> 17 deg, was 31; 10 dB -> 38, was 55; 20 dB -> 69, was 79), so close sounds a game
  pans only slightly (weapon handling, UI) stay near the centre instead of landing on one side; hard pans still reach
  +-90 deg. New key `[render] pan_center` (0.25..1.0, default 0.5; 1.0 = the old law, bit-identical) and
  `hrtfctl render --pan-center`. Level-neutral as before; no CPU, latency or classification change. The location tools'
  cp_lin pan targets follow the law (`make_game_stereo_signals.py --pan-center`, `PAN_CENTER` in `location_baseline.sh`).
- `hrtfctl run --latency default|low` (env `HRTF_LINUX_LATENCY`): `low` sets `PULSE_PROP='pulse.min.req=48/48000'` (appended to any existing value) for the command on every launch path, so Wine/Proton's winepulse uses a 10 ms period instead of 26.7 ms (roughly halves Proton's audio buffering). Default unchanged. New read-only `tools/latency_probe.sh` reports the running session's latency chain.
- System tray icon `hrtf-tray` (new crate `crates/hrtf-tray`, D-210..D-213): StatusNotifierItem (KDE Plasma) that shows the HRTF/bypass/game
  state and offers Enable/Disable, Bypass (A/B), "Run calibration" (opens a terminal with `hrtfctl fit`), Open config, Open guide, Quit tray.
  It only shells out to `hrtfctl` (no hrtf-core, nothing on the audio path). `tools/install.sh` now also installs the tray, its icons,
  a launcher and an autostart entry (nothing is started; tray reflects node faults, per-game nodes and the system-output state, D-214), the guide, and the systemd user unit FILE `hrtf-linux.service` (never enabled or
  started; an existing different one is saved as `.bak`); `--no-daemon-reload` added; `tools/release.sh` builds and ships `hrtf-tray`.
- Default stereo-upmix synthesis `xfade` (D-200..D-205): per-bin gains crossfaded over each block on consistent frames plus
  a junction splice; removes most of the block-boundary crackle of `bin` at the same placement, ~1.2-1.3x upmix CPU on dense
  content. `bin` (old default) and `bank` stay selectable (`upmix_synth`, `--upmix-synth`).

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
- **Crackle on dense music** (block-boundary step in the adaptive upmix): largely fixed after 0.1.0-pre.1 by the new default `upmix_synth = "xfade"` (D-200..D-205; unreleased): in-band edge ratio 2.4-3.0 -> 1.05-1.08 at block 128/256 and 1.17 at block 64 (1.0 = clean), ~1.2-1.3x upmix CPU on dense content, same placement as before. A small residue remains at block 64 and above 20 kHz; `upmix_synth = "bank"` removes it completely (opt-in, B>=128, worse placement of mixtures). The old synthesis stays available as `upmix_synth = "bin"`.
- Dry sounds can sound hollow or muffled from KEMAR's pinna notch near 6 to 10 kHz: lower `pinna_strength` (0.6 is a starting point) or run `hrtfctl fit`.
- Hard-panned sounds with reverb or early reflections are often passed through unprocessed (bypass-like), so the HRTF benefit is lost for them.
- Median-plane binaural content (straight ahead, behind, overhead) is relocated to the front; matrix-encoded stereo (UHJ, Pro Logic) is not decoded.
- Not verified: real Steam pressure-vessel fd passthrough of the lease, long-run xrun soak on an idle machine, any controlled listening test, `hrtfctl fit` with real playback.
- KEMAR data has no stated licence: replace with an open dataset (HUTUBS is a candidate) before any public release.
