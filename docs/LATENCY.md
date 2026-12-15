# Latency: target, budget, presets (2026-11-24, D-220..D-225)

Labels used everywhere below: **[M]** measured here (isolated PipeWire 1.4.2 instance or read-only on the live system),
**[S]** read from source code, **[L]** literature, **[E]** estimate / extrapolation (not measured). Raw data and scripts:
`evidence/latency/`. Nothing in this document has been applied to the live system.

## Headline

**Target ("inarguable", D-220): sound reaches the ear <= 10 ms after the game engine triggers it, with <= 1 ms jitter; of
that, the part this project adds (node + graph hop + sink/DAC buffering) should stay <= 3-5 ms.**

| Part of the chain | Today (default Proton game, Eitr 2) | Best SAFE setting | Can it reach "inarguable"? |
|---|---|---|---|
| (a) our part: hrtf node + extra graph hop | **0.27 ms** [M] (HRIR onset; node 0, hop 0) | same | **yes, already** |
| (a') graph quantum + USB sink buffer | **~31-63 ms** [M at q=1024, E at q=512] | ~8-11 ms (q=128, period-size 256) [E] | only at q=64 + period 128 (~4-5 ms) [E], CPU/xrun cost below |
| (b) Wine/Proton (winepulse + pipewire-pulse) | **p50 59-75 ms** (27-80) [M, emulated] | **p50 ~28-31 ms** (10-47) [M, emulated] | **no**: Wine's 10 ms WASAPI period x ~2-3 is a floor |
| (b') the game's own mixer buffer | 0-85 ms, engine dependent [L] | per-game only | only for games that expose a low buffer setting |
| (c) DAC + headphone | ~0.5-1.5 ms [E] | same | yes |

Honest summary: our own processing is already far below any threshold. The USB sink buffering and the graph quantum can be
pushed close to the target with two session settings the owner must decide on. A Proton game can't reach the target: Wine's
period sets a floor of about 20-30 ms (a Windows PC with WASAPI shared mode sits in the same range). With `--latency low`
plus the device setting, a typical Proton game drops from **~90-120 ms to ~37-40 ms** of audio path after the game's own
mixer [E, built from the measured parts]. A/V sync is fine at that level: the picture pipeline itself is 20-50 ms, and A/V
detectability starts at about 45 ms audio lead / 125 ms lag (ITU-R BT.1359). Below about 10 ms, i.e. the inarguable band,
needs a native Linux game with a small buffer.

## 1. Thresholds (why 10 ms / 1 ms, and why we hold our part to <= 3-5 ms)

* Instrument designers' guideline: action-to-sound **< 10 ms with < 1 ms jitter** [L] (Wessel & Wright 2002, cited in
  [McPherson, Jack, Moro, NIME 2016](https://nime.org/proc/mcpherson2016)).
* Professional percussionists rated a digital percussion instrument with **0 ms and 10 ms latency the same**, and rated
  **20 ms, and 10 ms +-3 ms jitter, significantly worse** [L]
  ([Jack, Mehrabi, Stockman, McPherson 2018](https://qmro.qmul.ac.uk/xmlui/bitstream/handle/123456789/44614/Jack%20Action-sound%20Latency%202018%20Accepted.pdf?sequence=1)).
  So 10 ms is the strictest well-supported threshold for "sound of my own action". Jitter matters as much as the mean.
* Monitoring a sound that also reaches the ear directly (your own voice or instrument on in-ear monitors) can be
  objectionable from about **1.4 ms** up to 42 ms, depending on instrument and monitor type. This is comb filtering /
  doubling, not delay detection [L] ([Lester & Boley, AES 123, 2007, paper 7198](https://www.aes.org/e-lib/browse.cfm?elib=14256)).
  It does not apply to game audio: the game's footstep has no acoustic twin. The physical mouse or key click heard through
  the open-back Sundara is a different sound, so the relevant limit there is auditory temporal order (tens of ms) [L,
  classical Hirsh 1959, not re-checked].
* Lenient bounds, for context: audio-latency JND in a general population **49 ms** at 0 ms base latency
  ([Regensburg 2024](https://epub.uni-regensburg.de/59003/1/JND_Audio_Latency.pdf)), continuous-gesture JND 20-30 ms
  ([Maki-Patola](https://users.aalto.fi/~hamalap5/publications/icmcarticlefinal10.pdf)), touchscreen button feedback 20-70 ms
  ([Kaaresoja 2016](https://theses.gla.ac.uk/7075)), A/V detectability +45 / -125 ms
  ([ITU-R BT.1359-1](https://www.itu.int/dms_pubrec/itu-r/rec/bt/R-REC-BT.1359-1-199811-I!!PDF-E.pdf)).
* Input-to-sound in a game also contains the game's input polling and simulation tick, before any audio exists (16.7 ms at
  60 Hz). That is outside every audio setting. "Total input-to-ear" can therefore only be inarguable in games with a fast
  tick **and** a short audio path. This document budgets the **audio path**: from the game handing samples to its audio API
  to sound at the eardrum.

Our share is held to <= 3-5 ms so that, with any engine that can do ~5 ms itself, the sum stays under 10 ms.

## 2. Measured and derived budget, per hop (48 kHz)

| # | Hop | Value | How known |
|---|---|---|---|
| 1 | Game's own mixer buffer (FMOD default 1024 x 4 = up to 85 ms ring; Unreal 1024-frame callback; Unity "Best latency" ~256 frames) | 0-85 ms | [L] [FMOD](https://documentation.help/fmod-studio-api/FMOD_System_SetDSPBufferSize.html), [UE](https://indxzero.github.io/ue544cvarwiki/articles/audiocallbackbufferframesize), [Unity forum](https://discussions.unity.com/t/dsp-buffer-size-differences-why-isnt-it-a-setting-per-platform/650034); per game, unknown for LoreRim/Skyrim (XAudio2) |
| 2 | winepulse period | **26.7 ms** default (Windows: 10 ms) | [S] wine master + ValveSoftware/wine proton_9.0/10.0/experimental_10.0: `pulse_probe_settings` asks minreq = 1 frame, pipewire-pulse clamps it to `pulse.min.req` = 128/48000, period = **10 x minreq**; mmdevapi clamps to >= 10 ms; shared mode duration >= 3 periods; stream tlength = 3 periods. [M] probe returned minreq 128 -> period 26.67 ms, granted tlength 66.7 ms, node.latency 640/48000 |
| 3 | pipewire-pulse buffer, newest sample written -> leaves the pulse stream (incl. the null sink) | **p50 74.6 ms** (42-80) game keeps buffer full; **p50 58.6 ms** (27-64) game keeps 2 periods | [M] `evidence/latency/winepulse_emu.py`: libpulse client that reproduces winepulse's negotiation, fake clock and write pattern, 3 runs x 10 s each, 0-1 underflows |
| 3' | same with `PULSE_PROP='pulse.min.req=48/48000'` (= `hrtfctl run --latency low`) | **p50 29-31 ms** (13-47) full; **p50 27-29 ms** (10-33) two periods; node.latency 240/48000 -> graph quantum 128 | [M] same tool, 3 runs each; 1-4 underflows per 10 s **in the Python emulator** on a host at load 31-39 (its own timer jitter; the default case shows 0-1). NOT verified with a real game |
| 3'' | `PULSE_LATENCY_MSEC=5/10/20` (the usual internet advice) | **broken**: 159-299 underflows / 8 s, buffer runs away to 165-323 ms | [M] libpulse overrides Wine's tlength to 8-15 ms while Wine still advances 26.7-50 ms per tick. Matches the Wine developers' remark that pulse latency above 10 ms is "de-facto broken" ([wine-gitlab](https://list.winehq.org/hyperkitty/list/wine-gitlab@list.winehq.org/message/JUIHWSEQZCEYTYH3HBVVOBNOUYP4R4QR/)). **Never use it with Proton** |
| 4 | Resampler (only if a stream's rate != graph rate) | 0 typical; 0.73 ms at quality 4, **2.0 ms at the owner's `resample.quality = 10`** (176 taps / 2 at 44.1 kHz) | [M] `spa-resample -v` tap counts, delay = taps/2 input samples. Wine opens at the mix format (48 kHz), so normally 0 |
| 5 | Graph hop game -> hrtf.sink -> hrtf.output -> device, vs a direct link | **0 samples** at q = 128/256/1024 (B=128), q = 64 (B=64) | [M] `evidence/latency/hop.sh`: one source, two paths into the same driver sink, recorded on its monitor |
| 6 | hrtf block adapter | 0 when q % B == 0; **B - gcd(q, B)** otherwise (q=64, B=128: **64 samples = 1.33 ms** [M]) | [M] + tests (adapter.rs) |
| 7 | HRTF itself | **13 samples = 0.27 ms** to the direct-sound onset (after the 18-sample common-lead trim, D-020); 0 algorithmic | [M] wet hop at every B/q; `tests/latency.rs` |
| 8 | Graph quantum (one cycle of buffering in the device's ring, see 9) | 1024 = 21.3 ms (today's idle default / Chrome), **512 = 10.7 ms with a default Proton game** (node.latency 640 rounds down), 128 = 2.7 ms with `--latency low` | [M] pw-top in the isolated instance; [M] live: Chrome requests 1024/48000 |
| 9 | USB sink (Eitr 2, snd-usb-audio, a BATCH device): ALSA delay | **live: min 1995 / p50 2507 / max 3029 frames = 41.6 / 52.2 / 63.1 ms** at q=1024, period 512, headroom 512, 64 periods | [M] read-only `/proc/asound/card2/pcm0p/sub0/status`, 200 samples |
| 9' | ... model | delay ~ [q + h, 2q + h] + X; PipeWire's target = quantum + headroom [S alsa-pcm.c]; for BATCH devices period = min(graph quantum at open, 1024) / 2 and **headroom += period** [S `recalc_headroom`]; X ~ 460 frames measured, roughly one ALSA period (USB URB queue, hypothesis) | [S] + [E]. Today's 512 headroom = the device was opened while the graph ran at 1024. It changes when the device reopens after suspend at another quantum: **nondeterministic** |
| 10 | DAC (Eitr 2 USB -> S/PDIF -> Schiit DAC: receiver + digital filter) + headphone acoustics | ~0.5-1.5 ms + < 0.1 ms | [E] typical delta-sigma filter group delay, not measured |

Sum for a default Proton game today: 59-75 (3, p50 by game behaviour) + ~0 (5-7, 0.27) + q=512 and h=512 device
~31-42 (8+9, [E], extrapolated from the q=1024 measurement) + ~1 (10) = **~90-120 ms**, plus the game's own mixer (1). The
pipewire-pulse measurement in (3) includes about one quantum of sink latency that overlaps with (8): error <= 1 quantum.

## 3. CPU and xruns at small quanta (what B=64/32 and q=64/32 cost)

`hrtfctl bench` (stereo upmix, independent noise, default `xfade`, host load ~10/16 cores) [M]: **B=32 8.45 %, B=64 4.72 %,
B=128 2.98 %** of one core. Scaled with the quiet-host factor from PERFORMANCE.md (~1.9x): B=64 ~2.5 % (inside the 3 %
gate), **B=32 ~4.4 % (fails the gate)**. Per-block overhead dominates below 64.

Live node in the isolated instance, 60 s stereo noise, wet, **no RT scheduling**, host load 11-26 [M]
(`evidence/latency/soak_runs.txt`). The node's ERR counter in pw-top, i.e. missed cycles of `hrtf.sink` / `hrtf.output`:

| q / B | 1024/128 | 256/128 | 128/128 | 64/64 | 32/32 | 64/128 |
|---|---|---|---|---|---|---|
| ERR hrtf.output + hrtf | 0 | 0 | 16 | 190 | 1724 | 554 |
| dsp max (us) / period (us) | 4485 / 21333 | 3267 / 5333 | 1540 / 2667 | 1145 / 1333 | 663 / 667 | 545 / 1333 |

Without RT, 128 already shows misses and 64 is not usable. The live session has RT (the node's audio thread ran SCHED_FIFO 83
in the first game test; the owner is in group `pipewire`), so these numbers are a pessimistic bound. They are not a pass:
the 1 h xrun gate at q=128 under game load is still open (PERFORMANCE.md). **q=32 / B=32 is rejected** (CPU gate plus misses).
q=64 / B=64 buys 1.3 ms over q=128 and doubles the wake-up rate of every client in the graph.

## 4. Presets (all opt-in; nothing changes unless the owner applies it)

| Preset | What | Expected audio path after the game's mixer (Proton) | Saves vs today | Risk | Revert |
|---|---|---|---|---|---|
| **safe** | `hrtfctl run --latency low -- %command%` (child gets `PULSE_PROP=pulse.min.req=48/48000`, nothing global; new in this tree) | ~28 (Wine) + q=128 sink: 23-26 ms if the device was opened at q=1024 (h=512 + X), 5-8 ms if opened at q=128 (h=64) ~ **35-55 ms** [E] | **~40-60 ms** | Wine runs at the Windows-standard 10 ms period; possible crackle in games that need big buffers (emulator saw rare underflows under load). Graph runs at q=128 while the game plays | drop `--latency low` (or `HRTF_LINUX_LATENCY=default`) |
| **low** | safe + WirePlumber rule for the Eitr 2: `api.alsa.period-size = 256` (-> period 128, headroom 128, deterministic) | ~28 + q=128: [256, 384] + X(~128) frames = 8-11 ms ~ **37-40 ms** [E] | further ~8-10 ms, and no dependence on the quantum at open | USB pointer granularity: a too-small headroom shows as xruns in `pw-top` ERR on the ALSA node. 128 frames = 2.7 ms is 2.7x the 1 ms URB rate (lowlatency=Y). Live session config, so the owner applies it | delete the rule file, `systemctl --user restart wireplumber` (owner) |
| **lowest** | low + `[node] block = 64` + a 64-frame graph (`node.force-quantum = 64` on the hrtf streams, `hrtf-pw --force-quantum 64` exists for tests), period-size 128 | ~28 + q=64, h=64, X~64: [192, 256] frames = 4-5.3 ms ~ **33-34 ms** [E] | further ~4-5 ms | 2x CPU of our node, 2x wakeups for all clients; xruns without RT measured above; the Wine floor is unchanged, so **not worth it for Proton** | block back to 128, remove force-quantum |

For **native Linux games** (no Wine): the pulse/pipewire stream buffer is the app's own choice (SDL3:
[`SDL_AUDIO_DEVICE_SAMPLE_FRAMES`](https://wiki.libsdl.org/SDL3/SDL_HINT_AUDIO_DEVICE_SAMPLE_FRAMES)). A per-game
`PIPEWIRE_LATENCY=128/48000` or `SDL_AUDIO_DEVICE_SAMPLE_FRAMES=128`, passed as `hrtfctl run -- NAME=value %command%`,
plus **low** gives about 2.7 (stream) + 8-11 (device) ~ **11-14 ms**, and with **lowest** about **6-8 ms**, i.e. inside the
target [E]. `PIPEWIRE_LATENCY` overrides the app's own request, so it can also raise it. Use it per game only, never
globally.

Not recommended: `PULSE_LATENCY_MSEC` with Proton (measured broken, row 3''); a global `pulse.min.req` change in
pipewire-pulse.conf (affects every pulse client, e.g. browsers); `api.alsa.disable-batch = true` on USB (headroom 0 on a
device whose pointer moves per URB: xrun risk for 1-2 ms); a global `clock.force-quantum`; direct ALSA from the game
(bypasses hrtf); winealsa (bypasses the pulse stream routing that `hrtfctl run` relies on, untested).

## 5. Proton notes

* Proton uses winepulse.drv through pipewire-pulse. The Proton script sets no PULSE_LATENCY_MSEC (checked: ValveSoftware/Proton
  proton_10.0 `proton`). The probe/period logic is identical in wine master and ValveSoftware/wine proton_9.0 / 10.0 /
  experimental_10.0 [S].
* GE-Proton and CachyOS Proton carry MR10792, "winepulse.drv: Don't advance read pointer past data not yet consumed by PA"
  ([thread](https://list.winehq.org/hyperkitty/list/wine-gitlab@list.winehq.org/thread/6GQNR3VMBTLXYEP6CUKSODHCJRFI3QMS/)).
  It throttles the fake clock against crackle and does not change the period. The emulator models upstream behaviour, so on
  GE-Proton 10-34 the safe preset should be at least as robust [E].
* PipeWire 1.6 raises the pipewire-pulse default quantum to 256 per a Wine developer
  ([wine-gitlab](https://list.winehq.org/hyperkitty/list/wine-gitlab@list.winehq.org/message/JUIHWSEQZCEYTYH3HBVVOBNOUYP4R4QR/)).
  After an upgrade, re-check the probe minreq with `tools/latency_probe.sh` while a game runs.
* pressure-vessel is expected to pass `PULSE_PROP` through (it is not in its rewritten set) [E, unverified]. Check:
  `tools/latency_probe.sh` while the game runs must show node.latency 240/48000 on the game's stream.

## 6. How to measure on the owner's machine (one command, read-only)

```
tools/latency_probe.sh            # while the game is making sound; --samples N for more delay samples
```

It prints the clock settings; every sink/stream with node.latency and pulse.attr (tlength/minreq); pw-top QUANT/RATE/ERR
of running nodes; for each running ALSA playback device the hw_params and min/p50/max of the live ALSA `delay` in frames and
ms; the hrtf node's quantum and adapter latency (`hrtfctl status`); and a summary that marks each value as measured or
derived. It writes nothing and changes nothing. (Its running-device path has only been exercised by the author's code
reading; first real use = first verification.)

## 7. Unverified / open

Real Proton game with `--latency low` (crackle check, real period via `WINEDEBUG=+pulse` if needed); pressure-vessel
passthrough of PULSE_PROP; X (~460 extra frames on the Eitr) and whether it scales with the period; device behaviour at
period-size 256; DAC group delay; RT xrun soak at q=128/64 on the live machine; the game's own mixer buffer for the owner's
games.
