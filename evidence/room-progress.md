# Room model + headphone preset (D-102 -> D-110..D-114) progress, 2026-11-03

Author: Opus (tier A). NOT yet Opus-reviewed (needs an independent review of `room.rs`, the `render.rs` room branch and
`SharedFir2::process_from_acc_split`).

## DONE
- `crates/hrtf-core/src/room.rs`: `Room` (mirrored early-reflection pairs near/far ear + velvet tail, 3 cascaded one-pole
  damping stages, preallocated power-of-two rings), `RoomParams` (+ `LIGHT`/`MEDIUM` UNTUNED presets, `set`, `validate`),
  `RoomPreset`, `HeadphoneType`, `effective_preset`.
- `render.rs`: `RenderConfig::room: Option<RoomParams>` (None = off = old code path, untouched); room on: HRTF branch via
  `SharedFir2::process_from_acc_split` (kept spectra inverse-transformed separately) -> `Room::process` -> + kept; LF direct
  branch and LFE added after, unscaled. `RenderInfo::room`.
- Tests `crates/hrtf-core/tests/room.rs`: golden fingerprints room OFF (auto/relocate B=64/128/256, stereo fixed, 5.1;
  recorded from the pre-room tree; relocate values equal the existing pre-v2 goldens), level neutrality (all < 0.1 dB, gate 0.5),
  zero latency (on == g_d x off before the first reflection, 1e-8 re peak), kept content untouched (passthrough on == off),
  reset, rate independence/validation. `tests/alloc.rs` extended to room on (all layouts, keep path).
- Plumbing: `hrtfctl render|bench --room off|light|medium|custom --headphone none|open|closed --room-param k=v,...`;
  `config/hrtf.toml` `[render] room`, `room_<param>`, `[headphone] type`; `hrtf-pw` config keys + tests, passed to
  `Renderer::new` (non-RT), `hrtfctl status` shows `room` / `headphone` (node status JSON).
- Gates: fmt, clippy -D warnings clean; `cargo test --release -p hrtf-core -p hrtf-cli` and `-p hrtf-pw --lib` green.
- CPU A/B (interleaved, 3 pairs, medians; host load ~60): see `evidence/room/cpu_ab.md`.
- 0.3 dB kept-level finding (D-113, DESIGN-upmix-v2 §7 limit 12): not a bug.
- Listening set `evidence/listen/room/` (5 items x off/light(open)/medium(closed), 16-bit, 12 MB), `tools/listen_room.sh`.
- Objective numbers `tools/room_metrics.py` -> `evidence/room/metrics.md` (+ metrics_table.md); location gate -> `evidence/room/location_gate.md` (class 1 cp_lin 0.0 deg PASS; full gate 7/18 metric-artefact failures on relocated content, D-114).

## IN PROGRESS
- (none)

## NOT STARTED / needs the owner
- Listening (externalisation is not measurable objectively); tune presets by ear (D-112 values are UNTUNED).
- Opus review of this diff.
- Live tuning without a node restart (config is read at start; restart the node after editing).
