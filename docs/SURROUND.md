# Virtual 5.1 / 7.1 output

## Automatic: `[node] layout = "auto"` (D-250..D-256, 2026-12-14)

One node for everything, meant for "Enable in the tray, then start any game". `hrtf.sink` is a **7.1 sink**, so a game sees
an 8-channel device and can choose stereo, 5.1 or 7.1 (a game without a speaker setting, e.g. an XAudio2 title, takes the
device's channel count and sends 7.1). The renderer then decides **from the signal** what it is getting:

| what arrives | rendered as | check |
|---|---|---|
| only FL/FR carry sound (stereo game, desktop apps) | the stereo upmix, bit-identical to `layout = "stereo"` | `detected: stereo` |
| FC, LFE or ONE surround pair (RL RR, or SL SR) | 5.1: fronts at +-30, centre, that pair at +-110 deg | `detected: 5.1` |
| both surround pairs | 7.1: rears +-150, sides +-90 deg | `detected: 7.1` |

`hrtfctl status` (lines `layout_mode: auto`, `detected:`) and the tray show the current mode (status line `... - input 5.1 surround`; icon: blue = stereo upmix, green with a `5` = 5.1,
purple with a `7` = 7.1; magenta with `3D` is reserved for true spatial input, which nothing produces yet; D-257);
the node log has one line per change.

**Turn it on** (your config is never rewritten; `tools/install.sh` prints the same line):

    sed -i 's/^layout *= *"[^"]*"/layout = "auto"/' ~/.config/hrtf-linux/hrtf.toml
    # then Disable + Enable in the tray (or: hrtfctl off; hrtfctl on). Per game: nothing else, `hrtfctl run -- %command%` reads the same config.

**Revert:** set the line back to `layout = "stereo"` and Disable + Enable.

**How it switches** (never while it would be heard as a jump, D-251):
* Everything that is not FL/FR is always rendered from its speaker direction, from its first sample: nothing is gated, no
  look-ahead, no added latency. The detection only decides how the FRONT pair is rendered.
* Stereo -> surround: at once, in the block where FC, LFE or a surround channel first reaches -72 dBFS. The fronts move from the
  upmix to two speakers at +-30 deg by a 40 ms crossfade (no click). If nothing was playing, the switch is instant and the
  stream is the exact 5.1 / 7.1 render from its first sample. This is the ONE audible change per game start: front content
  that was playing through the upmix narrows to +-30 deg and gets 1.2-1.8 dB quieter over 40 ms (the level difference between the stereo upmix and the fixed
  surround render of the same fronts; owner decision pending, not changed here).
* 5.1 -> 7.1: when the second surround pair first sounds; same 40 ms crossfade (the first pair moves +-110 -> +-150 or +-90).
* Back to stereo: only in silence. All 8 channels below -72 dBFS for 0.25 s (always required) AND either no stream is linked to the sink any more (a game
  quit: within ~2 s) or no surround channel has sounded for 60 s. A surround game whose fronts play alone (menu music, a
  quiet stretch) therefore stays exactly as it is, however long, as long as something sounds.
* A stereo source that an engine copies to the surrounds (RL = FL and RR = FR exactly: BioShock's second stream, XAudio2 style
  up-matrix) is treated as the stereo it is: upmixed once, the copies dropped. After real surround content has appeared it is
  rendered literally (4 speakers). If such a copy stops matching the fronts, it must differ for 50 ms before that alone
  promotes (a single glitched block or xrun breaks the match too, D-258); meanwhile only the difference is rendered at
  +-110 deg, from its first sample, so nothing is delayed or lost.
* Dither or noise below -72 dBFS on the other channels is rendered but does not switch anything.

**Limits (by design, not fixable from the summed signal):**
* A stereo app playing INTO the sink while a surround game runs is rendered at +-30 deg without the upmix (the sink mixes
  all streams; the fronts can have only one treatment). It gets the upmix back after the game's streams are gone.
* A copied-stereo stream mixed with any OTHER stream that plays at the same time is not an exact copy any more and promotes
  to 5.1 (measured on the BioShock capture: both streams summed -> 5.1 from 5.5 s, one change).
* In a 5.1 game that also plays an exact copy on the OTHER pair, the mix reads as 7.1 (rears at +-150).
* After 60 s without any surround sound plus a 0.25 s silence the node is back in stereo; the next surround sound promotes
  again (one more 40 ms front crossfade if the fronts are sounding then).
* Stereo that never pauses after a surround game (a music player that keeps playing, no 0.25 s silence on all channels)
  stays at +-30 deg without the upmix until its first gap, even after the game's streams are gone and after 60 s.
* A glitch or xrun on ONE channel promotes when the evidence is new content: a burst >= -72 dBFS on FC, LFE or a surround
  that was not a copy promotes at once and holds for 60 s (only the copy-pair case has the 50 ms guard).
* A 7.1 game whose rears sound before its sides (or the reverse) has that first pair at +-110 deg (read as 5.1) until the
  other pair first reaches -72 dBFS; then one 40 ms move to +-150 / +-90.
* The -72 dBFS threshold is measured at the node, i.e. after the stream and sink volume: at a low sink volume quiet surround
  content can stay below it (it is still rendered from its speaker directions; only the fronts keep the upmix).
* The level and the +8.5 dBFS peaks of hot 5.1 mixes are those of the fixed 5.1 render (no limiter, D-016; unchanged).

**Verified** (`evidence/auto/results.txt`, isolated PipeWire 1.4.2 + WirePlumber + pipewire-pulse; `crates/hrtf-core/tests/auto.rs`):
sink and `pactl` show 8 channels; a winepulse-style probe gets the 8-channel map with `PULSE_SINK` (hrtfctl run) and with
hrtf.sink as the default sink (tray); a stereo stream through the auto node is bit-exact (-240 dB) against the stereo render,
5.1 (RL/RR and SL/SR labels) and 7.1 streams against the offline auto render; after the stream ends `detected` returns to
stereo; a stereo app + a 5.1 stream = one promotion, no flapping. Real captures (offline): BioShock 5.1, 284 s: ONE change
(27.157 s, the first surround sample), then bit-identical to the fixed 5.1 render; its copied-stereo stream alone: no change
and bit-identical to the stereo render of its fronts, although it has ONE 256-sample capture glitch on FL at 6.58 s (before D-258 that
glitch promoted it to 5.1 for 60 s; now only the glitch's difference is rendered for those samples); the four
stereo captures: bit-identical to `layout = "stereo"` (`evidence/auto/real_captures.txt`).
**Not verified:** a real Proton or native game on the auto node, listening, the tray line on a live Plasma session.

**What each audio API sees** (the requirement: anything that asks the device for its layout must get the maximum, 7.1).
The sink itself is verified; the client libraries were NOT run here and their sources were NOT read in this session: the
right column is what they are known to do, to be confirmed with `tools/capture_game.py` on the first game of each kind.

| path | what it asks | sees with `auto` | status |
|---|---|---|---|
| PipeWire native client, `pw-link`, `pw-dump` | the node's ports / `audio.position` | 8 ports FL FR FC LFE RL RR SL SR | verified |
| PulseAudio client (`pactl`, any libpulse app) | sink sample spec + channel map | `float32le 8ch`, front-left ... side-right | verified, default sink and `PULSE_SINK` |
| libpulse stream with `PA_STREAM_FIX_CHANNELS` (how winepulse probes a device) | "give me the device's channels" | 8 ch, the 7.1 map | verified with `pacat --fix-channels`, both ways |
| Wine / Proton WASAPI `GetMixFormat` (winepulse) | the probe above -> `WAVEFORMATEXTENSIBLE` | 8 ch, 7.1 mask | not verified in Wine |
| XAudio2 2.7+ (Proton: FAudio on WASAPI), mastering voice with default channels | the mix format | 8 ch: 3D sounds panned over 7.1 | not verified |
| DirectSound / X3DAudio speaker config (Wine) | the mix format's channel mask | 7.1 | not verified |
| OpenAL Soft (pulse or pipewire backend, `channels` not forced) | the sink's channel map | 7.1 output mode | not verified |
| FMOD / Wwise (pulse or WASAPI output, speaker mode "default") | the driver's channel count | 7.1 | not verified |
| SDL2 / SDL3 (pulse or pipewire) | the spec the GAME requests (SDL3 "device default": the sink's 8 ch) | what the game asks; 8 if it asks for the default | not verified |
| ALSA apps through pipewire-alsa | the `default` PCM's channel range | up to 8 | not verified |

A game that spreads one source over all 8 channels promotes straight to 7.1 (both pairs sound in the same block: no
intermediate 5.1 step when nothing was playing before). A library that keeps sending 2 channels is rendered by the stereo
upmix as before.

## Fixed layouts

`[node] layout = "5.1"` or `"7.1"` makes `hrtf.sink` a surround sink: a game that sends discrete channels gets each one rendered
from its own speaker direction. Tested 2026-12-14 in an isolated PipeWire 1.4.2 + WirePlumber + pipewire-pulse instance
(`evidence/surround/`). No real game has used it yet.

**Use it only for games that really output 5.1/7.1.** A stereo stream into a surround sink does NOT get the stereo upmix (below).
Keep the main config on `stereo` and select surround per game with a profile.

## Try it (per game, main config untouched)

1. Make a profile from your own config (keeps your fitted values):

       mkdir -p ~/.config/hrtf-linux/profiles
       sed 's/^layout = "stereo"/layout = "5.1"/' ~/.config/hrtf-linux/hrtf.toml > ~/.config/hrtf-linux/profiles/surround51.toml
       grep '^layout' ~/.config/hrtf-linux/profiles/surround51.toml     # must print layout = "5.1"

   For 7.1 use `"7.1"` and `surround71.toml`.
2. Make sure no HRTF node is running: `hrtfctl off` (or Disable in the tray), and wait 10 s after the last game. **If a node is
   already running, `--profile` is ignored** (only `run.log` / stderr says so).
3. In the game's Steam launch options add `--profile surround51` before `--`, keeping your other variables:

       /home/marth/.local/bin/hrtfctl run --profile surround51 --no-inherit-lease -- %command%

4. Start the game, then choose the matching speaker setting in the game's audio menu (5.1 with `surround51`, 7.1 with
   `surround71`). Many games read the speaker layout at start: restart the game after changing the profile.

**Revert:** remove `--profile surround51` from the launch options (and delete the profile file if you like). Nothing else changed.

The other switch is `layout = ...` in the main `hrtf.toml`. It then applies to the tray / `hrtfctl on` and every game. There is no
CLI toggle or tray item for the layout. `hrtf-pw --layout 5.1` exists for manual runs.

## Check in game

* `hrtfctl status`, line `layout:`, shows what the SINK is (`6 ch [FL FR FC LFE RL RR] -> core 5.1 (exact)`). It does not show
  what the game sends.
* What the game sends: `python3 tools/capture_game.py 30` while several things make sound around you. It writes one WAV per
  stream to `~/.local/state/hrtf-linux/capture/`. The file always has the sink's channel count (6 or 8), even for a stereo game,
  so look at which channels carry signal:

       cd /mnt/gaming/modlists/Projects/hrtf-linux && python3 -c 'import sys,numpy as np; sys.path.insert(0,"tools"); from m2_compare import read_wav
       x,_=read_wav(sys.argv[1]); print(np.round(20*np.log10(np.abs(x).max(0)+1e-12),1))' ~/.local/state/hrtf-linux/capture/FILE.wav

  Order: FL FR FC LFE RL RR (SL SR). Only the first two loud = the game is outputting stereo: change its setting or go back to the
  stereo node. A centre channel carrying dialogue and RL/RR active when sounds are behind you = real surround.
* By ear: a sound behind you should stay behind; dialogue should sit straight ahead.

## Verified (isolated instance)

* Node starts in both layouts; sink ports and `pactl list sinks` map: `FL FR FC LFE RL RR` and `... SL SR`, 48 kHz float.
* A probe like winepulse's (2-channel request, `FIX_CHANNELS`, `PULSE_SINK=hrtf.sink`, no device) is answered with the sink's 6/8
  channel map, also from inside `hrtfctl run` (node is up before the game starts).
* Every channel, played alone: the recording is bit-exact (-240 dB null) against `hrtfctl render --layout` of the same file,
  through `pw-cat`, and through pulse in both WAVE and ALSA channel order. 5.1 with side labels (SL SR) is also exact.

  | channel | 5.1: ILD / ITD | 7.1: ILD / ITD |
  |---|---|---|
  | FL / FR (+-30 deg) | +-9.8 dB / +-250 us | +-9.8 dB / +-250 us |
  | FC (0) | 0 / 0 | 0 / 0 |
  | LFE (no direction, both ears) | 0 / 0 | 0 / 0 |
  | RL / RR (5.1: +-110; 7.1: +-150) | +-17.6 dB / +-812 us | +-7.4 dB / +-271 us |
  | SL / SR (7.1: +-90) | - | +-16.4 dB / +-729 us |

  Sign: positive = left (left ear louder and earlier), so every channel is on the correct side. Front vs back is carried by the
  spectrum, which ILD/ITD do not show; it rests on the bit-exact match with the offline renderer.
* LFE: low-passed into both ears at `lfe_gain_db` (default -6 dB per ear). Bypass drops it.
* Layout mismatch (done by PipeWire, measured): **7.1 stream into a 5.1 sink** = SL/SR added to RL/RR at -3 dB.
  **5.1 stream into a 7.1 sink** = its surrounds play from the BACK (+-150), not the sides. So match the game to the node.
* **Stereo stream into a surround sink:** goes to FL/FR only (bit-exact; the other channels are digital silence, PipeWire did not
  upmix with this machine's default configs), so it is rendered as two fixed speakers at +-30 deg. The stereo upmix is bypassed:
  nothing goes wider than 30 deg or behind, and it is 1.5 dB (5.1) / 2.0 dB (7.1) quieter than through the stereo node.
  A `channelmix.upmix` setting of your own could change this (none found in your PipeWire configs).
* `tools/capture_game.py` records 6 and 8 channel streams with every channel in the right column, bit-exact.
* Cost, 20 s of noise on every channel, quantum 1024-2048, host load high: node process 3.8 % of one core (stereo upmix),
  1.9 % (5.1), 2.2 % (7.1). No adapter latency added, pw-top ERR 0, no missing input/output buffers.

## How games see the layout (from source, not tried with a real game)

Read from `dlls/winepulse.drv/pulse.c` in [Wine master](https://github.com/wine-mirror/wine/blob/master/dlls/winepulse.drv/pulse.c)
(the same functions are in [Valve's proton_10.0](https://github.com/ValveSoftware/wine/blob/proton_10.0/dlls/winepulse.drv/pulse.c)):

* When the audio driver loads in the game process, it probes every sink and the default device with a 2-channel stream that asks
  the server to fix the channel layout. The reply becomes the device's mix format. So the sink must exist and have the surround
  map **before the game starts**.
* The default device is probed without a name, where libpulse uses `PULSE_SINK` (set by `hrtfctl run`). So `hrtf.sink` does not
  need to be the system default.
* The default device's `PhysicalSpeakers` value (which DirectSound-era games may use) is the OR of ALL sinks' channel maps. A
  7.1 HDMI device can make a game believe in 7.1 while the HRTF sink is stereo; PipeWire then folds it down.
* Games that pick their own device, or `PIPEWIRE_NODE`/ALSA paths (`winealsa`), ignore `PULSE_SINK`. Keep the default `winepulse`.
  [GE-Proton 10-28 notes](https://gamingonlinux.com/2026/01/ge-proton-10-28-brings-fixes-for-duet-night-abyss-world-of-tanks-games-with-spatial-audio-and-more)
  describe `WINEALSA_CHANNELS=6|8` for spatial-audio games; not needed or tested here.
* Many games also need their own speaker setting; some Proton games stay stereo regardless.

### BioShock (unverified, web sources only)

* BioShock Remastered: a [Gameranx guide](https://gameranx.com/features/id/74383/article/bioshock-the-collection-control-sound-and-video-configuration-guide/)
  says it defaults to stereo and takes `SpeakerMode=SM_5_1` or `SM_7_1` in its ini under `AppData\Roaming\BioshockHD\Bioshock`
  (inside the Proton prefix), and that the output must be 48 kHz. The sink is 48 kHz here. Try the in-game speaker option first.
  It uses FMOD, so restart the game after changing it.
* The 2007 original: [PCGamingWiki](https://www.pcgamingwiki.com/wiki/BioShock) lists surround up to 7.1 (seen only as a search
  summary). Whether it works under Proton is unknown: check with `capture_game.py`.

## Not verified

A real Proton game in surround; pressure-vessel; real hardware output and listening (front/back, level of FC/LFE in a real mix);
RT scheduling; the tray with a surround config.

## Problems found (not fixed)

* `hrtf-pw` does not shut down cleanly on SIGTERM/SIGINT (all layouts, including stereo): 5 of 5 each died by the signal without
  logging `shutting down`. The signal handlers are registered after the worker, control and data-loop threads exist, so those
  threads do not block the signals. If the node inherits SIGINT ignored (a background job in a script), Ctrl-C/INT may do nothing.
  Harm is small (the next start replaces the stale socket), but it skips the orderly disconnect. Threading change, needs its own
  task.
* `config/surround-device.conf` and `surround-device-51.conf` create plain null sinks (`hrtf.surround71/51`) that nothing reads:
  installing one gives a silent device. They predate `layout`; **do not install them**.
* The per-channel level differs from stereo playback by design (D-033: every speaker equally loud).
