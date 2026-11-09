# hrtf-linux
Turns all game audio into HRTF binaural output on Linux/PipeWire: stereo is intelligently upmixed to a spatial
scene, surround streams use fixed virtual speakers, and everything is rendered with a generic HRTF (MIT KEMAR).
Targets: very low added latency, minimal CPU, no audible quality loss.
Optional: a virtual 5.1/7.1 sink so apps send discrete surround channels into the pipeline.
Status: M2 — native PipeWire node `hrtf-pw` (sink `hrtf.sink`, "HRTF Spatial Audio"), bit-exact vs the offline renderer in
isolated tests; `hrtfctl on|off|toggle|status|bypass|run` + `templates/hrtf-linux.service` (not installed). Offline tools:
`hrtfctl render|nulltest|bench|levels|info`. Integration test: `tools/m2_node_test.sh` (touches only its own nodes).
Output level matches plain headphone playback (no limiter, D-016). See `docs/ROADMAP.md`, `evidence/m2prep-2026-11-02.md`.

## First use
Install with `tools/install.sh` (`--dry-run` first), then follow `docs/USING.md` (calibrate for your headphones with `hrtfctl fit`, section 'Calibration') (Steam option, checks, A/B, rollback, logs, what is
unverified). End-to-end test with the installed binaries in an isolated PipeWire: `tools/e2e_fakegame.sh`.

## Per-launch enable (Steam launch option)
`hrtfctl run -- %command%` — set as the game's Steam launch option (hrtfctl on PATH, else the absolute path, e.g.
`~/.local/bin/hrtfctl run -- %command%`; with other wrappers: `hrtfctl run -- gamemoderun %command%`). The wrapper starts
the HRTF node if it is not running (it exits by itself 5 s after the last lease ended AND no stream is linked to it any more; a linked stream without a lease defers the exit, at most 10 min then it exits anyway, D-090), runs the game
with `PIPEWIRE_NODE=hrtf.sink PULSE_SINK=hrtf.sink` (only the game gets them) and never changes your default sink. When the
game exits the lease is dropped and the node stops. The game process inherits the lease socket, so outside containers a
launcher that backgrounds the real game keeps the node up until the last descendant holding the fd is gone (a browser,
updater or wineserver left running by the game keeps it up too). Under pressure-vessel (Steam Linux Runtime) the inherited fd
probably does NOT enter the container (`--pass-fd` is opt-in): only hrtfctl's own copy holds the lease, which is fine while
hrtfctl waits for its child, but a SIGKILLed/OOM-killed hrtfctl drops it and the node exits after the grace unless a stream
is still linked to it (D-090). If the node cannot be started via systemd-run, the fallback spawn leaves it as a descendant under
Steam's reaper: Steam then shows the game as running until the node exits, and Stop kills a node shared with other games.
The command's exit code is returned; a signal-killed child gives 128+n (not re-raised as a signal). Ctrl-C in a terminal
reaches the child twice (the process group gets it, hrtfctl also forwards it). Several games share one node. The node's output follows your default
sink (no `--target` in run mode). A node that is shutting down refuses leases; the wrapper then starts a fresh one, and if
that fails the game runs plain with a warning. If PipeWire dies the node exits 1 (`hrtfctl status` shows `pipewire: lost`).
* Proton/Wine: pipewire-alsa and native PipeWire clients honour `PIPEWIRE_NODE`, winepulse/pulse clients honour `PULSE_SINK`;
  Steam's pressure-vessel container passes both through in our understanding (NOT verified here). For surround from Wine
  see `WINEALSA_CHANNELS` (note only; the default node is stereo).
* Limits: games/engines that pick their own output device (explicit device selection, `SDL_AUDIODEVICE`, FMOD/Wwise
  device pickers, `pw-cat --target`) ignore the env hint and play on the normal sink, without hrtf. If the node cannot be
  started in ~10 s the game starts WITHOUT hrtf and a warning is printed to stderr; the game is not blocked by a failed start. It can still lose hrtf (not silence, normally) if the node dies later: streams that
  cannot be moved (`PA_STREAM_DONT_MOVE`/`node.dont-reconnect`) can stay unlinked and silent when the node exits under them; the
  linked-stream rule (D-090) avoids that for an idle exit, not for a crash or kill of the node.
* Options: `--profile NAME` (node config `~/.config/hrtf-linux/profiles/NAME.toml`, used only if `run` starts the node),
  `--name N`; env `HRTF_LINUX_OFF=1` (skip hrtf for one launch), `HRTF_LINUX_PROFILE`, `HRTF_LINUX_NAME`. `hrtfctl status`
  shows `leases`. See D-050.
