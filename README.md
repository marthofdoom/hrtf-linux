# Merismus

3D sound for headphones in Linux games. Merismus sits between a game and your headphones and places every sound around you: beside you, behind you or in front.

- **5.1 and 7.1 games:** each speaker channel is rendered from its real direction.
- **Stereo games:** sounds are separated by how they are panned and placed in the room. Anything that isn't clearly panned, such as sound that is already binaural, passes through untouched.
- **Per game or for everything:** a Steam launch option for single games, or a switch in the system tray.
- **Light:** no added delay beyond one audio block, and between 0.4 and 2 % of one processor core (measured with the built-in benchmark on a Ryzen 7 5800X).

It runs as its own PipeWire device. Nothing is loaded into the game.

> **Early pre-release.** It is developed and used on one PC, with KDE Plasma. How convincing it sounds depends on your ears; the built-in calibration helps.
>
> **About the name:** the project was called hrtf-linux. The published version still uses the old names, so the commands below start with `hrtf`. The rename follows with the next version.

## Install

You need PipeWire with WirePlumber, Rust (stable), clang and the PipeWire development headers (`libpipewire-0.3-dev` on Debian and Ubuntu).

```
git clone https://github.com/marthofdoom/hrtf-linux.git
cd hrtf-linux
tools/install.sh --dry-run    # shows what it would do
tools/install.sh              # builds and installs to ~/.local, no root needed
```

`tools/install.sh --uninstall` removes it again and keeps your settings.

## Use it

**For one game,** set this as its Steam launch option, with your own user name:

```
/home/<you>/.local/bin/hrtfctl run -- %command%
```

With other wrappers: `hrtfctl run -- gamemoderun %command%`. Your default audio device stays as it is, and the renderer stops when the game ends.

**For everything:** `hrtfctl on` and `hrtfctl off`, or the tray icon.

**Compare with and without:** `hrtfctl bypass on` and `hrtfctl bypass off`.

**Adjust it to your ears:** `hrtfctl fit` plays pairs of sounds, asks which one is better, and saves nothing until you confirm.

**5.1 and 7.1:** the device is stereo by default. Set `layout = "auto"` in `~/.config/hrtf-linux/hrtf.toml` to offer games 7.1 and let Merismus detect what they really send. See [docs/SURROUND.md](docs/SURROUND.md).

## Good to know

- Games that pick their own audio device can bypass Merismus.
- Under Proton, some games play side, back and height sounds on the wrong channels, for example GTA V Enhanced. That happens in Wine, before Merismus gets the sound. See the next section.
- Heights are not rendered separately yet.

## Which Proton, and do I need a launch option?

Merismus works with any Proton. **If it is switched on for everything, games need no launch option for it.**

Games that use Windows spatial audio, such as GTA V Enhanced, play some sounds on the wrong channels with other Protons. To get them right:

1. Use [GE-Proton11-19-merismus](https://github.com/marthofdoom/proton-ge-custom/releases/tag/GE-Proton11-19-merismus), an unofficial GE-Proton build.
2. Set `layout = "auto"` as described above, so that the game sees a 7.1 device.

That build detects Merismus by itself, so no launch option is needed here either. Only without Merismus, for example on real surround speakers, does it need `PROTON_SPATIAL_AUDIO_OBJECTS=128 %command%`.

A fix for every GE-Proton user is [proposed to GE](https://github.com/GloriousEggroll/proton-ge-custom/pull/1171).

## More

| | |
|---|---|
| [docs/USING.md](docs/USING.md) | Setup, checks, calibration, problems |
| [docs/SURROUND.md](docs/SURROUND.md) | 5.1 and 7.1 |
| [docs/RUN-WRAPPER.md](docs/RUN-WRAPPER.md) | How the launch option works, and its limits |
| [docs/DESIGN.md](docs/DESIGN.md) | How the rendering works |
| [docs/PERFORMANCE.md](docs/PERFORMANCE.md) | Measurements |
| [CHANGELOG.md](CHANGELOG.md) | Changes |

`docs/DECISIONS.md`, `docs/ROADMAP.md`, `CLAUDE.md` and `evidence/` are working notes from development.

## Credits and licence

The code is under the [MIT licence](LICENSE). The ear measurements are the KEMAR data by Bill Gardner and Keith Martin, MIT Media Lab, 1994; see [data/hrtf/ATTRIBUTION.md](data/hrtf/ATTRIBUTION.md).

Most of the code was written with AI (Claude), directed and tested by marth.
