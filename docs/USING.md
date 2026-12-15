# Using hrtf-linux in a game (first use)

Everything here is per-user, nothing is enabled system-wide. Background: README.md, D-050/D-060..D-064/D-090..D-092.

## 1. Install
```
cd /mnt/gaming/modlists/Projects/hrtf-linux
tools/install.sh --dry-run      # prints exactly what it will do, changes nothing
tools/install.sh                # builds (cargo --release), installs under ~/.local
```
Installs `hrtfctl` and `hrtf-pw` to `~/.local/bin`, the HRIR to `~/.local/share/hrtf-linux/hrtf/` (found by hrtf-pw via
`<exe>/../share/hrtf-linux/hrtf`, D-064), `~/.config/hrtf-linux/hrtf.toml` only if it does not exist (never overwritten; a
`diff` hint is printed), and the unit template to `~/.local/share/hrtf-linux/` (NOT installed as a unit, nothing enabled, no
WirePlumber script). `--prefix DIR`, `--no-build`, `--uninstall` (removes only what `install-manifest.txt` lists; keeps your
config). The bundled KEMAR HRIR has no stated licence (D-015): fine for your own use, do not redistribute it.

The installer also sets up the tray icon (section "Tray icon" below): `hrtf-tray`, its icons and launcher, an autostart entry (it
starts at your next login; nothing is started now), and the systemd user unit FILE `~/.config/systemd/user/hrtf-linux.service`
(never enabled or started by the installer; an existing different file is saved as `.bak`).

## 2. Steam launch option
Game -> Properties -> Launch Options:
```
/home/<you>/.local/bin/hrtfctl run -- %command%
```
Use the absolute path that `install.sh` prints (Steam hands the string to a shell, but do not rely on `~` expanding; if
`~/.local/bin` is on Steam's PATH, plain `hrtfctl run -- %command%` also works). Steam replaces `%command%` with the whole
launch chain (reaper / pressure-vessel / proton ... game.exe), so hrtfctl wraps all of it. Other wrappers go after `--`:
`... hrtfctl run -- gamemoderun %command%`. The game gets `PIPEWIRE_NODE=hrtf.sink PULSE_SINK=hrtf.sink` (only the game);
your default sink is never changed. First launch starts the node (about 1-2 s); it stops ~5 s after the game ends.
Environment variables for the game go right after `--`, as in a shell or `env`: `... hrtfctl run -- LD_PRELOAD=/path/lib.so PROTON_LOG=1 %command%`. Leading `NAME=value` words (up to the first word that is not one) become the game's environment; run.log records the names only. Words after the command are never interpreted, so `-- game FOO=1` passes `FOO=1` to the game. Your values override the `PIPEWIRE_NODE`/`PULSE_SINK` hint if you set those names.
Disable without removing the option: put `HRTF_LINUX_OFF=1` in front, i.e.
`HRTF_LINUX_OFF=1 /home/<you>/.local/bin/hrtfctl run -- %command%` (hrtfctl then runs the game plain).

## 3. Check it works (while the game is making sound)
```
~/.local/bin/hrtfctl status          # expect: node_reachable: true, pipewire: connected, leases: 1, state: running
pw-link -l | grep -A3 '^hrtf.sink:playback_FL'     # expect "|<- <game stream>:output_FL" under it
pw-link -l | grep -B1 -A2 'hrtf.sink.output'       # node output -> your real sink (follows the default sink)
pw-top                               # hrtf.sink and its output stream have ERR 0 (xruns count up if it struggles)
```
`hrtfctl status` exits 1 in run mode (it also checks the `hrtf-linux.service` unit, which `run` does not use): ignore the
exit code and `service_active: false`. If the game stream is NOT under `hrtf.sink` (it plays straight on your device) the
game picked its own output device (see Proton below); nothing is wrong with the node.

## 4. A/B and rollback
* A/B live: `hrtfctl bypass on` (plain stereo through the node, 10 ms crossfade) / `hrtfctl bypass off`. Bypass drops LFE.
* A/B the stereo upmix mode: set `upmix_mode = "relocate"` under `[render]` in your hrtf.toml (default `auto`;
  also `passthrough`), then restart the node or relaunch the game. There is no hot reload. `relocate` is the old behaviour
  that relocates everything (level about -0.3 dB on kept-type content); `auto` is the default. `hrtfctl status` shows
  `upmix_mode` next to `room` / `headphone`. Use `hrtfctl bypass on|off` for the bypass comparison.
* Rollback, in order of severity: `HRTF_LINUX_OFF=1` for one launch; remove the Steam launch option; `hrtfctl off` (stops a
  `hrtfctl on` service and restores the default sink; nothing to do if you only used `run`); `tools/install.sh --uninstall`.

* Crackle on dense music (a faint buzz/crackle tied to the block rate, no xruns): the default `upmix_synth = "xfade"`
  (D-200) removes most of it; a residue can remain at block 64. `upmix_synth = "bank"` under `[render]` (D-140; restart
  the node) removes the rest, but costs ~1.85x upmix CPU on dense content (keep the block at 128 or more) and places
  MIXTURES (a panned sound together with binaural/ambient sounds) less accurately. `bin` is the old default (crackles).
* Near-centre sounds too far to one side, or the centre too narrow: `pan_center` under `[render]` (D-240; 0.25..1.0,
  default 0.5; restart the node). It sets how far a MILD left/right level difference is placed off centre (0.5: a 5 dB
  difference lands at about 17 deg; 1.0, the behaviour before D-240: 31 deg; 0.25: 11 deg). Sounds panned fully to one side
  are at 90 deg for every value. Lower it if close sounds (weapon handling, your own footsteps) still pull to one side.

## 5. Logs and failures
* If `systemd-run --user` starts the node (normal path), its log is in the journal:
  `journalctl --user -u 'hrtf-linux-*' -e` (`systemctl --user list-units 'hrtf-linux-*'`).
* If systemd-run failed and `hrtfctl run` spawned the node itself: `$XDG_STATE_HOME/hrtf-linux/node.log`
  (default `~/.local/state/hrtf-linux/node.log`). Loud `ERROR`/`WARN` lines are real problems.
* The wrapper prints `hrtfctl run: WARNING: ...; running WITHOUT hrtf` to the game's stderr (Steam: `PROTON_LOG=1`, or start
  Steam from a terminal) when it could not get a node in ~10 s; the game then starts plain, never blocked.
* Typical: HRIR not found -> the error lists every path tried (D-064); node exits 1 after PipeWire restarts
  (`pipewire: lost`): just relaunch the game.

## 5a. If the game does not start
`hrtfctl run` always appends a log of what it did to `$XDG_STATE_HOME/hrtf-linux/run.log` (default
`~/.local/state/hrtf-linux/run.log`, rotated to `run.log.1` above 256 KiB), because Steam throws the wrapper's stderr away.
Each line is `UTC-time [wrapper pid] +ms-since-start message`. Read the last launch with `tail -n 40 ~/.local/state/hrtf-linux/run.log`:
* `argv=` / `parsed: cmd=` show exactly what Steam passed (every argument quoted; empty ones show as `""`) and `cwd=`.
* `node started via systemd-run` or `directly`, then `readiness wait: ready after N ms` (or `NOT ready`: the game then runs plain).
* `lease fd N (...); mode: ...`, `exec ...`, `child pid P started`, every `received signal S` / `forwarded signal S -> child P`
  (1 = HUP, 2 = INT, 15 = TERM), then `child pid P exited with code C` or `killed by signal S after N ms`, and the final exit code.
* No log at all means the wrapper never ran (bad launch-option path) or the state directory is not writable.

Bisect, one change per launch (set the env var in the launch option before `hrtfctl`, e.g. `HRTF_LINUX_OFF=1 hrtfctl run -- %command%`):
1. `HRTF_LINUX_OFF=1`: runs the command plainly, no node, no lease, no env. If the game starts now, the problem is hrtf-side.
2. `--no-inherit-lease` (or `HRTF_LINUX_NO_INHERIT=1`): the game does not get the lease socket; the wrapper holds the lease
   itself (D-092). This is the safe variant for containers (pressure-vessel / Steam Linux Runtime), at the cost that a
   SIGKILLed wrapper no longer keeps the node up on the lease alone.
3. `--no-env` (or `HRTF_LINUX_NO_ENV=1`): do not set `PIPEWIRE_NODE`/`PULSE_SINK` in the game's environment (the game then
   will not follow `hrtf.sink` by itself; link it with the routing rules or `pw-link`).
Flags go before the `--`: `hrtfctl run --no-inherit-lease --no-env -- %command%`. Everything after the first `--` is the
command, byte for byte.

To also see the wrapper's own stderr and the game's early output, redirect in the launch option:
`hrtfctl run -- %command% > /tmp/hrtf-launch.log 2>&1`

## 6. Proton specifics
* Games output stereo by default; the node is stereo (upmix to a spatial scene happens inside). For games with real 5.1/7.1
  output there is a surround node (`layout = "5.1"`/`"7.1"`, per game via `hrtfctl run --profile`): see docs/SURROUND.md.
  Or one node for both: `[node] layout = "auto"` (a 7.1 sink; stereo, 5.1 or 7.1 is detected from the signal and shown as
  `detected:` in `hrtfctl status` and in the tray). Opt-in, one config line: docs/SURROUND.md, first section.
* Wine's pulse/pipewire-alsa clients honour the env hint; games or middleware that choose their own device
  (FMOD/Wwise pickers, `SDL_AUDIODEVICE`) ignore it and play without hrtf (check with `pw-link -l`).
* Under pressure-vessel (Steam Linux Runtime) the env vars probably pass through, but the lease fd probably does not enter the
  container (D-092): the lease is held by hrtfctl itself, fine as long as hrtfctl lives. If hrtfctl is SIGKILLed/OOM-killed the
  node still waits while a stream is linked to it (D-090), then exits ~5 s after the stream ends. Stopping a game from
  Steam while the node was started by the direct-spawn fallback can kill a node shared with another game (D-092).

## 7. Real-time scheduling (check once)
`/etc/security/limits.d/25-pw-rlimits.conf` gives the `pipewire` group rtprio 95 / nice -19, but that group has no members,
so PipeWire runs SCHED_OTHER and can xrun under load. Fix (you run it, we do not): `sudo usermod -aG pipewire $USER`, then log
out/in. Verify: `chrt -p $(pidof pipewire)` should say SCHED_FIFO afterwards. While testing, close CPU hogs (browsers, builds,
other VMs): host load directly causes xruns (PERFORMANCE.md numbers were taken on a loaded host).

## 8. What is NOT verified live
No real Proton game has run through it. Not verified: pressure-vessel env and fd inheritance; the real `systemd-run --user`
start path (e2e uses a stub; the journal log location above is from systemd's documented behaviour); the xrun gate on an
idle host with RT scheduling; any listening session (localization, upmix behaviour, A/B). Verified in an isolated PipeWire
with the installed binaries: `tools/e2e_fakegame.sh` (exit code, leases, link, bit-exact vs `hrtfctl render`, node exit after
grace, two games share a node, wrapper SIGKILL, node-killed fallback for a pulse client).


## Known issue: `LD_PRELOAD=libgamemodeauto` in front of hrtfctl (found 2026-11-03)
On the owner's machine every process started with `LD_PRELOAD=/usr/$LIB/libgamemodeauto.so.0` stalls for ~30 s (measured: `/bin/true` 30.15 s,
`sh -c true` 30.13 s, `hrtfctl run -- true` 30.2 s; 0.008 s without the preload). `gamemoded` had been up 8 days, load average ~52, and logs
renice/ioprio errors and pkexec calls. Putting the preload directly before `hrtfctl` delays the wrapper (and every preloaded process in Steam's
launch chain) by 30 s; both launch attempts (run.log) showed a ~30 s gap before `hrtfctl run` started, then the chain exited 0 after ~8 s with no window.
Isolation test: remove the preload, launch with `hrtfctl run --no-inherit-lease -- %command%`. To keep GameMode for the game only, put it after the wrapper:
`... hrtfctl run --no-inherit-lease -- env LD_PRELOAD="/usr/\$LIB/libgamemodeauto.so.0" %command%`. Fixing gamemoded itself (`systemctl --user restart gamemoded`) is the owner's call.


## Timbre: `pinna_strength` (dry sounds that sound muffled or hollow)
KEMAR's dummy-head ear has a deep, wide notch around 6-10 kHz for sounds straight ahead (measured with `python3 tools/timbre_probe.py`:
about -13 dB at 8 kHz at azimuth 0, -9 dB in the near ear at 30 degrees). On dry, broadband sounds such as footsteps outside it reads as a hollow or
muffled timbre. The far ear's treble loss is head shadow (the level-difference cue) and is NOT touched.
`pinna_strength` (0..1, default 1.0 = unchanged) scales that pinna detail down at load time; ITD, ILD and overall level are kept.
Measured on the final code (8 kHz notch straight ahead / near ear at 30 degrees / far ear at 30 degrees): 1.0 = -13 / -9 / -19 dB, 0.6 = -7 / -5 / -13 dB, 0.3 = -4 / -2 / -9 dB.
Location check (s=0.5 vs 1.0, `tools/location_eval.py gate`): azimuth placement of pans is unchanged; spectral distance from the unmodified KEMAR ideal rises by design (0.4 -> 1.5-1.9 dB at the sides);
a few mixture/reverb/matrix items shift, because front/back and elevation cues weaken. The stereo upmix mostly places sources in the front hemisphere, so little is lost.
CPU: about +5 % of the upmix cost (2.2 % -> 2.3 % of one core at B=128), load time of the transform about 0.3 s.
Try it: run `tools/listen_timbre.sh` (original, then 1.0, 0.6, 0.3 on dry footsteps), then set `pinna_strength = 0.6` under `[render]` in
`~/.config/hrtf-linux/hrtf.toml` and relaunch the game (no hot reload). A starting value of 0.6 is my suggestion; it is untested by ear, so please judge.

## Personalisation: `itd_scale` and `pinna_freq_scale` (head and ear size)
Two more load-time knobs under `[render]` in `~/.config/hrtf-linux/hrtf.toml` (relaunch the game after editing; no hot reload).
Both default to 1.0 = unchanged KEMAR. They are the building blocks of the planned `hrtfctl fit` test (docs/DESIGN-personalise.md); until that
exists, change them only to experiment, one at a time, in small steps.
- `itd_scale` (0.7..1.3): head size. Scales the time difference between the ears for every direction. Above 1 = a bigger head: side sounds
  pull further to the side; below 1 = smaller. Only the later ear is moved, so latency, sounds straight ahead/behind and the tone are unchanged.
- `pinna_freq_scale` (0.8..1.25): ear size. Moves the ear's notches and peaks (above ~3-5 kHz) up or down by this factor, e.g. 1.15 moves the
  8.3 kHz notch straight ahead to 9.5 kHz. Above 1 = smaller ears. Head shadow, level differences and timing are kept. It combines with
  `pinna_strength` (moved first, then softened).
- Out-of-range values stop the node with an error that names the range. `hrtfctl info --itd-scale S --pinna-freq-scale F` prints what the
  transform did; `hrtfctl render ... --itd-scale S --pinna-freq-scale F in.wav out.wav` renders a file for an A/B.
- Cost: the HRIR gets longer (48 kHz: 821 taps -> ~910 with `itd_scale`, ~1150 with `pinna_freq_scale`): stereo upmix CPU about +5-10 %
  (2.2 % -> 2.4 % of one core at B=128 with both at the extremes). `pinna_freq_scale` 1.25 starts the sound one sample later (21 us).
- The repo's location check compares against unmodified KEMAR, so it cannot tell you whether a setting suits you; only listening can.

## Calibration: `hrtfctl fit`
The one place for subjective tuning (D-101, D-167). Run it in a terminal while wearing the headphones you game with, and again whenever you swap headphones.
- **How long / what:** about 10-14 short A/B trials, a few minutes. Four aspects, one at a time: `itd_scale` (sides vs inside the head), `pinna_freq_scale` (hollow or dull), `pinna_strength` (muffled footsteps), `upmix_synth` (crackle on dense music; xfade vs bank).
- **Each trial:** you hear A, then B (levels matched, order randomised). Answer `1`, `2`, `s` (same), `r` (replay) or `q` (quit). Per aspect: the two extremes first; then the winner against a point halfway to the default; then the best against the default, played twice with A and B swapped: a change from the default is kept only if it wins both times (this guards against always preferring the first or second sound). `upmix_synth` (bank) follows the same rule and is skipped if your config has `upmix = false` or `upmix_mode = "passthrough"`. `s` on the first trial keeps the default and skips the aspect. Later aspects are judged with your earlier choices applied.
- **Volume and device:** set a comfortable volume first. The tool plays on the current default sink with `pw-cat` and never changes the sink or the volume; it records the device name.
- **Result:** a summary table and the `[render]` lines, also written to `~/.local/state/hrtf-linux/fit-result.json`. If every answer ends at the values your config already has, it says "No changes: your current settings already match the result." and neither asks nor touches the config. A mild consistent lean (e.g. the milder setting won its comparisons and then ties with the default) is kept (D-190). Only after `y` to "Save these settings?" does it change `~/.config/hrtf-linux/hrtf.toml` (backup `hrtf.toml.bak-fit-YYYYMMDD` first; only the fitted keys whose value changed are written, comments and other keys stay). Restart the game or node to apply (no hot reload). `q` or Ctrl-C at any time changes nothing.
- **Options:** `--no-save` (never write the config), `--aspects itd_scale,pinna_strength` (subset), `--config PATH`, `--hrir PATH`, `--answers 1,2,s,...` (scripted, for tests). `hrtfctl fit --reset` restores the four keys to their defaults after a backup and a confirmation.
- Stimuli use the config's `[render]` upmix settings (and `[node] block`), so you judge what the node will play. Room model settings are not applied.
- **Before you run it:** if the default output is the HRTF sink, run `hrtfctl off` first (the tool refuses otherwise). If it cannot safely edit your config (unusual layout, read-only file) it changes nothing and prints the lines to paste into `[render]` yourself.

## Tray icon

`hrtf-tray` puts a headphone icon in the Plasma system tray (StatusNotifierItem). It is only a front end: it runs `hrtfctl` for you and
never touches the audio path. The icon shows the state: blue + green dot = HRTF node running, grey with a cross = off or unavailable,
orange with pause bars = bypass on, red with an exclamation mark = a node fault (unprocessed passthrough, latched) or a lost PipeWire connection.
While the node is running the icon also shows what the input is rendered as (D-257): blue = stereo upmix, green with a `5` = 5.1,
purple with a `7` = 7.1 (with `layout = "auto"` this follows the detected content; an idle node is blue). Magenta with `3D` is reserved
for true spatial input and never appears today. Hover for the state and the mode (`Rendering: ...`).

- **Header (greyed):** `HRTF: on - bypass off - 1 game`, `HRTF: off`, `HRTF: starting ...`, `HRTF: FAULT - unprocessed passthrough, restart it`, `HRTF: exiting`, or
  `hrtfctl unavailable` (hrtfctl not found or failing; the controls are greyed). Refreshed every 2 s while the menu was recently opened or the state changed in the
  last 30 s, else every 10 s. `... - system output` means hrtf.sink is the DEFAULT output: all system audio (not just one game) goes through it.
  `HRTF: on (per-game)` means a node started by `hrtfctl run` (a Steam launch option) is answering while the systemd unit is off.
- **Enable HRTF (make it the default output) / Disable HRTF (restore the previous output):** `hrtfctl on` / `hrtfctl off`: they start/stop the systemd user unit and
  switch the system default output to / from hrtf.sink (never enabled at login). While a per-game node is running, Enable is greyed (`hrtfctl on` refuses then, because
  the node would vanish with its game); the tooltip says so.
- **Bypass (A/B):** `hrtfctl bypass on|off`, checked while bypass is on (needs the node running).
- **Run calibration (hrtfctl fit)...:** opens konsole (else xdg-terminal-exec, x-terminal-emulator, xterm) running `hrtfctl fit`. It is greyed with "turn HRTF off first" while hrtf.sink is the default output (use `Disable HRTF`, see the calibration section).
- **Open config / Open guide:** `xdg-open` on `~/.config/hrtf-linux/hrtf.toml` (an error item appears if it does not exist) / the installed copy of this guide.
- **Quit tray:** closes the icon only; the node keeps running.
- **Errors** from hrtfctl appear as a desktop notification (if `notify-send` exists), in the menu as "Last error" (Dismiss error), and on stderr.

Only one tray runs per login (a second `hrtf-tray` exits quietly). At login the tray waits up to 60 s for the panel before giving up.
Start it by hand with `~/.local/bin/hrtf-tray &`.

**Remove it:** `rm ~/.config/autostart/hrtf-linux-tray.desktop` (no autostart; `hrtf-tray --uninstall-hint` prints this, honouring `XDG_CONFIG_HOME`), `pkill -x hrtf-tray` (stop it now), or
`tools/install.sh --uninstall` (removes the binary, icons, launcher, autostart entry and, if it is still exactly what the installer wrote, the unit file; when the installer had
saved a unit of yours as `hrtf-linux.service.bak`, that file is put back). Reinstalls keep your first `.bak` plus the newest three of the installer's own timestamped ones (other `.bak.*` files are yours and never deleted); a symlinked unit/launcher is moved aside as a link, never written through. Run `--uninstall` with the same `--prefix` / `--config-dir` / `XDG_CONFIG_HOME` as the install.

Not verified live (2026-11-12): the real Plasma tray (icon rendering, menu, click handling, notifications). It was run headless against a fake watcher on a private bus.
