# CLAUDE.md — hrtf-linux

Low-latency stereo/surround → binaural (HRTF) renderer for PipeWire, built for gaming on Linux.
Sessions start fresh: anything the next session needs goes in this file, `docs/DECISIONS.md`, or `docs/ROADMAP.md`.
Global model roles in `~/.claude/CLAUDE.md` win on any conflict.

## Read in this order
1. This file. 2. `README.md`. 3. `docs/DESIGN.md` (spec). 4. `docs/DECISIONS.md` (settled; don't re-litigate without new evidence). 5. `docs/ROADMAP.md`. 6. `docs/PERFORMANCE.md`.

## Non-negotiables (owner, 2026-11-02)
- **Extremely performant.** Budgets in `docs/PERFORMANCE.md` are gates, not goals. Benchmark every DSP change.
- **No quality loss.** Full-length HRIRs (no truncation), f32 or better end to end, no resampling in the signal path
  (HRIR is resampled once at load), no dither/limiter/gate/loudness tricks; output must be level-neutral vs. the input (D-016), null-tested against a reference convolution.
- **Main feature = low-latency upmix + HRTF.** The virtual 5.1/7.1 device is OPTIONAL and secondary; never trade
  main-path latency or quality for it.
- Generic HRTF (MIT KEMAR default, any SOFA loadable) is good enough. Per-user HRTF and per-headphone EQ are out of scope (D-008): owner swaps headphones often.

## Gaming first (owner, 2026-11-02)
This is a gaming renderer, not a music one; apply this to every judgment call.
- Localization beats tonal polish: keep ITD/ILD, front/back and elevation cues intact; transients (footsteps, shots, reloads)
  stay sharp and punctual, with no smear or pre-ringing beyond the HRIR itself (`tests/latency.rs`, `tests/upmix.rs` click tests).
- Latency is the top constraint (A/V and input sync). Leave CPU headroom for the game: beat `docs/PERFORMANCE.md` where possible.
- Stereo upmix: bias toward a stable, precise direct-source estimate (no jitter, wandering, pumping or band-by-band flipping)
  over wide decorrelated ambience. A sound's perceived direction must not jump between blocks.
- Real 5.1/7.1 game output is the highest-quality path: keep it exact (plain convolution, null-tested).

- **Location fidelity (D-028, top priority for the stereo upmix):** never render content at a different location than the mix intended. Game stereo may carry rear/height cues; relocate only what is provably amplitude-panned, otherwise pass the original cues through (level-matched). Stereo upmix matters far more than native surround.

## Engineering rules
1. Audio thread: no allocation, locks, syscalls, logging, or panics (`panic = "abort"`). All setup in constructors.
2. Never mask a failure. Log loudly off-thread; a documented degrade (bypass on error) is a contract, not a mask.
3. Observe it running before building on it (measure latency/CPU, listen, null-test).
4. Scope discipline: do exactly what the brief asks; stop and report if it seems to need more.
5. Licence MIT. Check dependency licences. KEMAR's SOFA file has NO stated licence (D-015): fine as a dev dataset, but do not redistribute it in a public release; replace with an openly licensed or self-built set before open-sourcing. No GPL code copied.

## Agents (per global file)
`sonnet-coder` writes code from a precise spec. **Tier A = Opus-authored:** audio-thread/real-time code in `hrtf-core`
process paths, PipeWire/LV2 ABI in `hrtf-pw`, threading. **Opus reviews every diff.** Fable only as a stated escalation.
`sonnet-chore`/`haiku-coder` for menial edits.

## Layout
- `crates/hrtf-core` DSP (conv, sofa, spatial, layout) · `crates/hrtf-cli` `hrtfctl` offline tool · `crates/hrtf-pw` PipeWire node
- `config/` templates (`surround-device.conf`, `hrtf.toml`) · `wireplumber/scripts/` routing · `data/hrtf/` KEMAR SOFA
- `evidence/` measurements, null-test results, listening notes · `tools/` helper scripts

## Environment
PipeWire 1.4.2, WirePlumber 0.5.8, Rust stable. Local build is fine here (no CI-only constraint).

## Current state (handoff, 2026-11-03 evening)
- **Ready for the owner's first real-game test.** Final checks on the finished tree: `cargo test --release --workspace` 131 passed / 0 failed, clippy -D warnings clean, fmt clean, `tools/e2e_fakegame.sh` OVERALL PASS (isolated instance, installed binaries), `tools/install.sh --dry-run` OK. Live session untouched by agents (verified repeatedly): nothing installed in ~/.local or ~/.config, default sink = Eitr 2.
- **Built:** M1 core; upmix v2 Stage 1/1.1/1.2 (classify + passthrough, `mode=auto` default; D-080..D-084); native node `hrtf-pw` (+ `[render] upmix_mode auto|relocate|passthrough`); `hrtfctl on|off|toggle|status|bypass|run|routing print`; WirePlumber routing (`wireplumber/`, not needed for first test); per-launch Steam option `hrtfctl run -- %command%` with leases and auto-exit; installer `tools/install.sh`; first-use guide `docs/USING.md`; optional room model (PARKED, default off, D-115, NOT Opus-reviewed).
- **First live attempts (2026-11-03, LoreRim via MO2, native Steam, Proton GE 10-34):** launch with the wrapper showed nothing; `~/.local/state/hrtf-linux/run.log` shows the child (steam-launch-wrapper -> reaper -> proton) exiting 0 after ~8 s, with or without PIPEWIRE_NODE/PULSE_SINK and with the lease not inherited. Root-cause lead (not yet confirmed by a successful launch): `LD_PRELOAD=libgamemodeauto` makes EVERY process on this machine take 30 s to start (gamemoded sick, see docs/USING.md 'Known issue'); the launch option put it before hrtfctl. Next test for the owner: remove the preload, `hrtfctl run --no-inherit-lease -- %command%`. Follow-ups: log process start delay and warn on LD_PRELOAD in hrtfctl; consider whether Steam's launch session times out when the chain starts 30 s late.
- **Follow-up (2026-11-03):** the owner's second attempt put `VAR=value` words after `--` without `env`; run.log showed `cannot run LD_PRELOAD=...: No such file or directory` (0.8 s failure). Make `hrtfctl run` accept leading NAME=value words after `--` as env assignments (like `env`) or fail with a clear hint; give users complete launch lines (docs/USING.md). Real first-launch test still pending with line A (no preload, `hrtfctl run --no-inherit-lease -- %command%`) then line B (`-- env LD_PRELOAD=... %command%`).
- **Root cause of the failed launches (2026-11-03/04): NOT hrtf, NOT the Proton version (D fails on GE-Proton10-34 and 11-1).** `/mnt/gaming` (bcachefs, 7 devices, mounted degraded=yes) returns EIO on recently written files: usvfs_x64.dll (so MO2 fails with c0000005 at import), ModOrganizer.ini, 84 of 322 files under LoreRim/profiles (modlist.txt, loadorder.txt, plugins.txt, saves). sysfs shows IO errors on cache NVMes nvme.cache.a (read 442 / write 444 / csum 13) and nvme.cache.b (read 754 / write 106); fs errors incl. reconcile_bp_to_missing_btree_ptr at 2026-11-03 19:31. OWNER'S READING (2026-11-04): a load-related ADAPTER error, expected to clear after a reboot; do not attempt repair, and re-test `md5sum LoreRim/usvfs_x64.dll` after the reboot before debugging anything else. Agents must NOT repair the filesystem. hrtf testing resumes after the reboot (re-run the launch Line A from docs/launch-options.txt, then check run.log); the wrapper itself was verified fine in run.log. A good copy of the DLL (same size as the broken one) exists at Projects/Linux-Storage-DLL/Tools/replay/dlls/rc3/usvfs_x64.dll (md5 24929042355408e7f8dc748150ae6093). Separate machine issue: LD_PRELOAD=libgamemodeauto stalls every process 30 s (docs/USING.md Known issue).
- **Backup of this project (no target/):** /var/tmp/hrtf-linux-backup-2026-11-04.tar.gz (+ .sha256), on the ext4 root volume (home and the project are both on the bcachefs array). Project files were all readable (228/228) at backup time.
- **Owner first-use steps (only the owner does these):** `tools/install.sh`; Steam launch option `/home/marth/.local/bin/hrtfctl run -- %command%` (absolute path); play; verify per `docs/USING.md` (`hrtfctl status` leases 1; `pw-link -l` shows the game under hrtf.sink; node exits ~5 s after quitting); A/B with `hrtfctl bypass on|off` and `upmix_mode = "relocate"`. Not verified live: real `systemd-run` start, pressure-vessel fd passthrough, a real Proton game, xrun gate, any listening.
- **Realtime:** owner added themself to group `pipewire` (limits file grants rtprio 95) which applies after the next login. Until then `tools/rt-boost.sh` (rtkit, no sudo) re-applies SCHED_RR 20 to PipeWire data loops; it was applied once manually (pids 2428, 2433) and is lost when PipeWire restarts. Host load average was 58 on 16 cores.
- **CHECKPOINT 2026-11-04 (late), paused by the owner. First real-game test DONE (LoreRim via MO2 + Proton, `hrtfctl run --no-inherit-lease -- %command%`):** the game stream linked into hrtf.sink, node exited cleanly, 0 xruns, node audio thread SCHED_FIFO 83, directionality sounded correct, overall effect comparable to Windows Sonic / Dolby (a little rough). Earlier launch failures were NOT hrtf: bcachefs EIO (owner: adapter fault under load, cleared by reboot) and a 30 s `LD_PRELOAD=libgamemodeauto` stall caused by the owner's gamemode.ini start= command (fixed: ~/.config/gamemode.ini now runs ~/.local/bin/gamemode-start.sh; backup gamemode.ini.bak-2026-11-03).
- **Two defects the owner heard, both now addressed as OPT-IN options (2026-11-08):** (1) CRACKLE on dense music = block-boundary step in the adaptive upmix (edge/inner d2 3.7-9.6 vs 1.0 clean; `tools/edge_probe.py`, `crates/hrtf-core/tests/edge.rs`). Fix = `upmix_synth = "bank"` (time-domain synthesis): edge 0.91-1.00, but it FAILS two gates as a default (class-5 mixtures 32 -> 36-41 deg mean, front/back flips up; CPU 1.85x on dense content, B=64 over budget), so it is opt-in; default `bin` = shipped behaviour, bit-identical (D-140..D-142). Research idea not built: causal min-phase per-bin gain filters (est. 2-3x upmix cost). (2) TIMBRE: dry footsteps muffled/hollow = KEMAR pinna notch -13 dB at 8 kHz; `pinna_strength` (0..1, default 1.0, 0.6 suggested) finished and documented (D-130..D-133; notch -13/-7/-4 dB at 1.0/0.6/0.3; CPU +5 %; ITD shift <= 8.8 us at 0.5). Both are meant to be chosen in the calibration script (`hrtfctl fit`), not by ad-hoc owner tests.
- **State of the tree (2026-11-08):** `cargo test --release --workspace` 177 passed / 0 failed / 11 ignored, fmt clean, clippy -D warnings clean. NOT Opus-reviewed: pinna.rs + plumbing, the bank synthesis (spatial.rs BandBank/SynState/band_coef/synthesise) + plumbing, the room model.
- **PRE-RELEASE ON HOLD (D-150):** `tools/release.sh 0.1.0-pre.1 --publish-github` (local tarball + tag, then PRIVATE repo marthofdoom/hrtf-linux, KEMAR included, private only). CHANGELOG.md is a DRAFT. Owner chose to wait for the crackle fix and `pinna_strength` before cutting. Nothing has been pushed or created on GitHub.
- **Next work, in order:** (1) the calibration script `hrtfctl fit` (D-101): aspects pinna_strength, upmix_synth bin/bank, plus new setup-time knobs itd_scale and pinna_freq_scale; (2) Opus reviews (pinna, bank, plumbing); (3) cut the pre-release (D-150; CHANGELOG draft needs the bank/pinna entries); (4) Stage 1.3 (D-115): hard pan + reverb falsely kept, partial-w comb, n>0 bin sums; (5) Opus reviews of pinna/room; (6) idle-host xrun soak; (7) KEMAR -> open dataset, `hrtfctl fit` personalisation (D-100/D-101); (8) `hrtfctl run` accept leading NAME=value words.
- **OWNER RULE (2026-11-08): no ad-hoc listening tests or A/B asks.** All subjective tuning goes into the calibration script `hrtfctl fit` (D-101, docs/DESIGN-personalise.md): aspect by aspect, extremes then 1-2 follow-ups, then the next aspect (aspects: head size/ITD scale, pinna scale, pinna detail strength = `pinna_strength`, optional base subject). Until it exists, do all measurable/computable work without bothering the owner; report only blockers or finished milestones. `tools/listen_timbre.sh` and evidence/listen/* are internal prototypes of that tool, do not ask the owner to run them.
- **Owner decisions pending:** D-036 (exact-mono L==R stays relocated to front: recommended yes), D-082 (pan+reflection block-size dependence accepted?), pan-law profile.
- **Owner decisions made:** B=128 (PipeWire quantum 1024); bypass drops LFE; KEMAR dev-only (D-015); location fidelity top priority (D-028); stereo upmix matters far more than surround; room model parked (D-115).
- **Never touch without the owner:** live default sink, ~/.config, systemd units, running pipewire/wireplumber. Agents test in isolated instances only (short paths like /tmp/hlg; /tmp is a 16 GB tmpfs: clean scratch copies of target/ dirs, they reached 9 GB).
- Run the location tools with plain `python3` (numpy is in the user site; `-I` hides it). Progress logs: `evidence/*-progress.md`.
