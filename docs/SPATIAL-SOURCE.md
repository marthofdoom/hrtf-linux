# Windows Spatial Audio (ISpatialAudioClient) as a source under Proton

Research note, 2026-12-14. No code changed. Question (owner): "We are essentially replacing Windows Spatial Audio, so if
we CAN connect and spoof to get that as a source we should."

Legend: **[V]** verified here from source code, binaries or a local scan; **[W]** from a cited web source;
**[I]** inferred (reasoned, not tested).

## TL;DR

- Under every Proton/Wine build checked, ISpatialAudioClient (ISAC) is a **static-bed-only mixer with 0 dynamic objects**.
  Per Microsoft's own rule, 0 dynamic objects means "spatial sound is off", so well-behaved games fall back to their
  normal WASAPI/XAudio2 path. Today there is nothing extra to "connect to". [V][W]
- The static bed that does exist has two channel-mapping bugs (side/back swapped for 7.1 beds, BackCenter mixed into
  FL). [V by reading; not run]
- Many games on this machine contain ISAC code (static IID scan, 17 of ~45 titles, incl. Cyberpunk, Witcher 3, Starfield,
  BG3, Oblivion Remastered, Forza Horizon 6). Skyrim SE and BioShock Remastered do **not**. [V]
- Recommended path: a small Wine/Proton patch (expose N dynamic objects, pan them into a 7.1.4 bed in Wine, fix the
  mapping bugs, env-gated), plus a 12-channel (7.1.4) input on our node used only for that stream. Cheapest first step:
  a `WINEDEBUG=+mmdevapi` log from 2-3 of the ISAC-capable games to see whether they even open ISAC with 0 objects.

## 1. What Wine's ISpatialAudioClient implements today

Sources read: Wine master `dlls/mmdevapi/spatialaudio.c` (970 lines, gitlab.winehq.org HEAD 7a89cb87, fetched
2026-12-14); Valve `ValveSoftware/wine` branches `proton_10.0` (997), `experimental_11.0` (1003), `bleeding-edge` (1044);
`dlls/mmdevapi/devenum.c`; `dlls/winepulse.drv/pulse.c`; `include/spatialaudioclient.idl`. Local binaries: `strings` on
`mmdevapi.dll` of Proton Experimental (experimental-11.0-20261209), Proton 10.0-4b, GE-Proton10-34,
proton-cachyos-11.0-20260602: all carry the same trace strings (`Don't know how to mix dynamic object yet`,
`static_mask_to_channels`, `SAC_GetMaxDynamicObjectCount`), i.e. the same implementation. [V]

| Item | Behaviour | |
|---|---|---|
| Enabling | Always available: `IMMDevice::Activate(IID_ISpatialAudioClient)` -> `SpatialAudioClient_Create`, no setting/registry gate. bleeding-edge additionally probes the device with 48 kHz f32 mono at creation. | [V] |
| Object format | Exactly one: 48 kHz, 32-bit float, mono (`SAOFE_GetCount` = 1). Anything else -> `AUDCLNT_E_UNSUPPORTED_FORMAT`. | [V] |
| `GetMaxDynamicObjectCount` | FIXME, returns **0**, S_OK. | [V] |
| `GetAvailableDynamicObjectCount` | FIXME, returns 0, S_OK (2021 Gofman commit changed it from E_NOTIMPL to success). | [V][W] |
| Activating a dynamic object | `SPTLAUDCLNT_E_NO_MORE_OBJECTS`; if one existed: "Don't know how to mix dynamic object yet". `SetPosition`, `SetVolume` = E_NOTIMPL. | [V] |
| `GetNativeStaticObjectTypeMask`, `GetStaticObjectPosition`, `IsSpatialAudioStreamAvailable` | E_NOTIMPL. | [V] |
| Other interfaces | No ISpatialAudioClient2, no `ISpatialAudioObjectRenderStreamForHrtf`, no `ISpatialAudioMetadataClient` (Atmos metadata). Any other stream IID -> E_NOTIMPL. | [V] |
| Static objects mapped | FL, FR, FC, LFE, SL, SR, BL, BR, **TFL, TFR, TBL, TBR**, BackCenter (13). Bottom* (8.1.4.**4**) not mapped. | [V] |
| Output | Sums each static object into one interleaved f32 buffer and opens a normal shared `IAudioClient` on the same endpoint (`AUTOCONVERTPCM`), with `nChannels`/`dwChannelMask` derived from the app's `StaticObjectTypeMask`, at the device period. So a 7.1.4 bed becomes a 12-ch pulse stream with mask FL FR FC LFE BL BR SL SR TFL TFR TBL TBR, independent of the device's own channel count. | [V] |
| hrtfapo (`CreateHrtfApo`, the XAudio2 HRTF APO) | Stub (FIXME). | [V] |

### Bugs found while reading (not runtime-tested)

1. **Side/back swap for 7.1 beds.** `static_mask_to_channels` assigns output slots in AudioObjectType order
   (FL FR FC LFE **SL SR BL BR** ...), but WAVEFORMATEXTENSIBLE channels are ordered by mask bit
   (SPEAKER_BACK_LEFT 0x10 < SPEAKER_SIDE_LEFT 0x200), and winepulse maps channels in bit order (`pulse_pos_from_wfx`).
   With both side and back objects active, SideLeft audio lands on the BL position and vice versa. 5.1-side beds and the
   height channels are unaffected (their slot order matches bit order). [V by reading]
2. **BackCenter goes to channel 0.** `AudioObjectType_to_index(BackCenter=0x20000)` = 16, but the map is filled
   sequentially (BackCenter at index 12); `static_object_map[16]` stays 0 from `calloc`, so BackCenter is mixed into FL.
   The same index gap means activated Bottom* objects (allowed when present in the app's mask) also mix into channel 0.
   BackCenter should also precede SL in slot order (0x100 < 0x200). [V by reading]

### winepulse and >8-channel devices

- Device format (`convert_channel_map`): if the sink's map fits stereo/quad/5.1/7.1 it is rounded to that; otherwise
  "oddball format, report truthfully": a 7.1.4 PipeWire sink is reported as 12 ch with TFL/TFR/TBL/TBR bits.
  `PKEY_AudioEndpoint_PhysicalSpeakers` reports the same mask. Top channels map both ways
  (TOP_FRONT_LEFT <-> SPEAKER_TOP_FRONT_LEFT, TOP_REAR_* <-> SPEAKER_TOP_BACK_*, top centre too). [V]
- Consequence: making `hrtf.sink` 12-ch would make **every** legacy game see a 12-ch mix format. Wine's X3DAudio is
  FAudio's F3DAudio, whose `F3DAudioInitialize` accepts only mono..7.1-surround masks (`kAllowedSpeakerMasks`); a
  height mask is rejected. Skyrim SE uses XAudio2_7 + X3DAudio1_7 [V], so a 12-ch default sink risks broken 3D audio
  there. [V source, I effect]. On Windows, legacy apps under Windows Sonic see a 7.1 endpoint [I]; we should mirror
  that: device stays <= 7.1, heights only via ISAC.
- Proton ships only `winepulse` and `winealsa` unix drivers (no winepipewire) [V: Proton Experimental lib dir].

## 2. Which games use ISAC / Windows Sonic / Atmos

Microsoft [W, learn.microsoft.com spatial-sound]: static bed up to 8.1.4.4 (17 objects); dynamic objects per format on
Windows 22621+: Windows Sonic 128, Dolby Atmos headphones 128, Atmos HDMI 20 (+7.1.4 bed); "When Microsoft Spatial Sound
is not available ... GetMaxDynamicObjectCount ... will be 0." Middleware wraps it: Wwise 2021.1+ System Audio Device
"Allow 3D Audio" / System Audio Objects (Main Mix + Passthrough Mix + objects; "3D audio is only activated if the
platform supports it") [W, Audiokinetic blog, Varjo, Dolby]; FMOD Studio `FMOD_OUTPUTTYPE_WINSONIC` (1.10+, renders
7.1.4 and objects) [W, fmod.com]; Unreal `MicrosoftSpatialSound` plugin / `SpatialAudioClientInterop` [W, Epic docs].
Titles named by Microsoft/Dolby/press: Gears of War 4, Rise of the Tomb Raider, Assassin's Creed Origins, Super Lucky's
Tale, Battlefield 1 / 2042, Borderlands 3, Back 4 Blood [W; lists dated, not exhaustive].

Local static scan [V]: byte search for IID_ISpatialAudioClient (`bbf8e066-aaaa-49be-9a4d-fd2a858ea27f`) in every
`.exe`/`.dll` of both Steam libraries. A hit means the code **can** use ISAC, not that it does at runtime:

- In the game exe: Baldur's Gate 3, BeamNG.drive, Crimson Desert, Cyberpunk 2077, FF VII Rebirth, Forza Horizon 6,
  GTA V Enhanced, Jedi Survivor (+Wwise), Mass Effect LE (ME2/ME3), Oblivion Remastered (+Wwise), Ratchet & Clank
  Rift Apart, Starfield, The Witcher 3 (dx12), Far Cry 6 (`FC_m64d3d12.dll`), Star Wars Galactic Racer
  (`SpatialAudioClientInterop.dll`).
- Only via an FMOD library (used only if the game selects WINSONIC output): Assetto Corsa Competizione / Rally,
  Tainted Grail, WRC Generations.
- No hit: Skyrim SE, Fallout 3/NV/4, BioShock Remastered, DiRT 4 / Rally 2.0, Project CARS 2, P5R, Like a Dragon 8,
  FF XII, others.

What these games do under Proton today is **unknown** [I]: with 0 dynamic objects, a Microsoft-pattern engine treats
spatial sound as off; one that opens a static 7.1.4 bed anyway goes through Wine's mixer (bugs above) and arrives at
our 7.1 sink with heights folded down by PipeWire's channel mixer.

## 3. Options to expose it

| Option | What it gives | Effort | Stock Proton? | Risk |
|---|---|---|---|---|
| A. 12-ch (7.1.4) input on hrtf-pw only | Heights from games that already open a 7.1.4 bed under Wine (count unknown, probably few). Needs height HRIRs (KEMAR has +/-40 deg etc., DESIGN.md notes sparse elevation). | Medium (layout, conv, tests; tier A in hrtf-core/hrtf-pw) | Yes | As default sink: every legacy game sees 12 ch (X3DAudio rejects it, Skyrim). Must be a separate sink or per-game opt-in. Does nothing for dynamic objects. |
| B. Wine patch, "objects into bed": report N dynamic objects (e.g. 16-128) behind an env var, implement SetPosition/SetVolume, VBAP-pan objects into a 7.1.4 bed in Wine, implement GetNativeStaticObjectTypeMask (7.1.4) and GetStaticObjectPosition, fix the two mapping bugs. Optionally route the ISAC stream to a separate pulse sink (env var) so the device can stay 7.1. | Games switch to their spatial path (Wwise/FMOD/engine objects incl. heights). Loss: objects quantised to 12 virtual speakers (phantom images), not per-object HRTF. No D-028 problem (no relocation guesswork). | ~300-600 lines C in mmdevapi, plus A. Upstreamable (bugs at least; objects-to-bed is a plain renderer like Wine already does for statics). | No: custom Proton (our build or proposed to GE/CachyOS/Valve) until upstream. | Low anti-cheat risk (builtin DLL, same as GE builds) [I]. Behaviour change for every ISAC game when enabled (Wwise then sends a separate passthrough stereo stream, etc.), hence env-gated. |
| C. Wine patch, objects out of band: as B, but pass each object's mono audio + position to hrtf-pw (e.g. one PipeWire stream with 12 bed + K object channels and a control port / shared ring for positions, via a winepulse/unixlib path). | Exact per-object HRTF at the true direction, what Windows Sonic does. | High: new protocol, unixlib, sync of positions to samples, new renderer mode (time-varying HRIR per object, crossfades), K up to 128 convolutions. | No; not upstreamable (no Linux object-audio standard) [I]. | Same as B, plus maintenance per Proton release. CPU budget (PERFORMANCE.md) at 128 objects is a real question. |
| D. Shim/override DLL (native `mmdevapi` built from patched Wine, `WINEDLLOVERRIDES=mmdevapi=n,b`) | Same as B/C without a custom Proton. | B/C effort + build per Proton version | Technically, but ISAC is only reachable through `IMMDevice::Activate` / `ActivateAudioInterfaceAsync` in mmdevapi, so the shim must replace all of mmdevapi, whose unix-call ABI with winepulse changes between Wine versions [I]. | Fragile; a non-builtin DLL in system32 is visible to anti-cheat module scans (EAC/BattlEye) [I]. Not recommended. |
| E. Runtime hook (inject, patch the vtable) | Same | High | Yes | Highest anti-cheat risk. Not recommended. |

## 4. BioShock / Skyrim

- **Skyrim SE** (LoreRim stock exe): imports `XAudio2_7.dll` + `X3DAudio1_7.dll`, no ISAC IID [V]. Under Proton that is
  Wine's FAudio-based XAudio2; output channel count follows the endpoint mix format. Spatial-audio work gives Skyrim
  nothing; its best path is what we already do (native 5.1/7.1 or the stereo upmix). Keep the device <= 7.1 for it.
- **BioShock Remastered**: `BioshockHD.exe` imports `DSOUND.dll` + `fmodex.dll` (FMOD Ex, pre-WINSONIC), no ISAC IID [V].
  Same conclusion. BioShock Infinite / 2 Remastered not installed, not checked.

## 5. Route B status (2026-12-14): built and tested locally, NOT submitted

Code lives outside this repository (Wine is LGPL): `/mnt/gaming/modlists/Projects/proton-spatial` (README.md there;
GE-Proton11-19 + 6 commits in `dlls/mmdevapi/spatialaudio.c`; PR drafts and contribution rules in `pr-drafts/`).

- Both mapping bugs of section 1 are now **[V] at runtime** (unpatched GE-Proton11-19 Wine, isolated PipeWire, 12-ch
  null sink): 7.1 bed SideLeft arrives on RL and BackLeft on SL; BackCenter arrives on FL. Also found: Bottom*
  objects land on unrelated channels, and the frames given to `SetEndOfStream` are not played.
- Opt-in `PROTON_SPATIAL_AUDIO_OBJECTS=<count>` (max 128): dynamic objects, `SetPosition`/`SetVolume`, lifetime rules,
  panned into a 7.1.4 bed. Measured: an object at each speaker direction arrives on exactly that channel at source
  level, constant power in between, no step on position jumps. Unset = sample-identical output to the unpatched build.
- **Heights need route A here.** PipeWire 1.4.2 drops TFL/TFR/TRL/TRR completely (silence, no fold-down) when the sink
  has no such positions [V, measured for native and pulse clients]. The patch therefore uses the top channels only if
  the device mix format has them, else folds heights to FL/FR/BL/BR; `PROTON_SPATIAL_AUDIO_BED=7.1.4` forces a
  12-channel stream. For heights in hrtf-linux: a separate 12-channel (7.1.4) input node with height HRIRs, the game
  started with both variables, and a routing rule that sends the game's 12-channel stream to that node (the 8-channel
  `hrtf.sink` must stay the default device, see 'winepulse and >8-channel devices'). Until then the patch gives
  objects on the 7.1 ring only.
- Not tested: any real game, a real Proton (container) build, winepulse from Wine, Windows behaviour, listening.
- Submission: WineHQ refuses LLM-generated code (Developer FAQ) and Valve points to that rule ("upstream first");
  GE has no such rule. Details and verbatim quotes: `proton-spatial/pr-drafts/CONTRIBUTION-RULES.md`.

## Recommendation

1. Cheapest first step (no code): run 2-3 ISAC-capable games (e.g. Cyberpunk 2077, Witcher 3 dx12, Oblivion Remastered)
   with `PROTON_LOG=1 WINEDEBUG=+mmdevapi` and grep the log for `SAC_ActivateSpatialAudioStream`,
   `StaticObjectTypeMask`, `MaxDynamicObjectCount`. That tells us whether games open ISAC with 0 objects (then A plus the
   bug fixes already matter) or skip it (then only B/C helps).
2. If they skip it: build option B in a private Proton build, env-gated, and test whether the games switch to 3D audio
   (the log shows object activations and positions). Upstream the two mapping fixes regardless.
3. Only consider C after B shows games really emit objects and the quantisation is audible in `hrtfctl fit`-style
   comparisons; it is the only route to Windows-Sonic-grade per-object rendering, and the most expensive.

## Sources

- Wine: https://gitlab.winehq.org/wine/wine/-/raw/master/dlls/mmdevapi/spatialaudio.c, `.../devenum.c`,
  `.../dlls/winepulse.drv/pulse.c`, `.../include/spatialaudioclient.idl`, `.../dlls/hrtfapo/main.c`
- Valve: https://raw.githubusercontent.com/ValveSoftware/wine/{proton_10.0,experimental_11.0,bleeding-edge}/dlls/mmdevapi/spatialaudio.c
- FAudio: https://raw.githubusercontent.com/FNA-XNA/FAudio/master/src/F3DAudio.c
- Wine commit "mmdevapi: Return success from SAORS_GetAvailableDynamicObjectCount()": https://list.winehq.org/pipermail/wine-cvs/2021-March/152312.html (title from search index; page not loaded)
- Microsoft: https://learn.microsoft.com/en-us/windows/win32/coreaudio/spatial-sound ,
  https://learn.microsoft.com/en-us/windows/win32/api/spatialaudioclient/nf-spatialaudioclient-ispatialaudioclient-getmaxdynamicobjectcount
- Wwise: https://blog.audiokinetic.com/authoring-for-audio-objects-in-wwise , https://developer.varjo.com/docs/get-started/spatial_audio_wwise , https://games.dolby.com/atmos/wwise
- FMOD: https://fmod.com/docs/2.03/api/welcome-whats-new-110.html
- Unreal: https://dev.epicgames.com/documentation/unreal-engine/API/Plugins/MicrosoftSpatialSound/FMicrosoftSpatialSound
- Game lists: https://news.xbox.com/en-us/2017/11/13/xbox-one-x-windows-sonic-dolby-atmos-feature/ ,
  https://www.pocket-lint.com/de-de/spiele/news/dolby/141761-dolby-atmos-fur-spiele-was-ist-es-und-welche-spiele-unterstutzen-es
- Local: `strings` on Proton mmdevapi.dll builds listed above; IID byte scan of both Steam libraries
  (script kept in the session scratchpad, read-only).
