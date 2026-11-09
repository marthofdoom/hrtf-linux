# WirePlumber per-stream routing (D-040)

Routes playback streams to the `hrtf.sink` node (`spatial`) or leaves them on the normal default sink (`bypass`),
by rules in `[routing]` of `config/hrtf.toml`. Needs WirePlumber 0.5 and the node running (`hrtf-pw`).

## Rules (`hrtf.toml`)
```toml
[routing]
default = "bypass"                      # profile when no rule matches
[[routing.rule]]
match = { "media.role" = "Game" }       # keys: media.role, application.name, application.process.binary, node.name, ...
profile = "spatial"                     # spatial | bypass
```
Values: exact string, `"~regex"` (e.g. `"~^steam_app_.*"`), `"!not-this"`. All keys of a rule must match; the last matching
rule wins. A stream that already has an explicit target (`target.object`, pavucontrol move) is never touched.

### Proton / Wine rules (UNVERIFIED, examples only)
The default rule (`media.role = "Game"`) matches almost nothing coming from Proton/Wine (they normally set no role), so with the
default config nothing is routed. Candidates to try, NOT tested against a real Proton game here (check the real property values
first with `pw-cli ls Node` / `pw-dump` while a game plays):
```toml
[[routing.rule]]
match = { "application.name" = "~^(wine|Wine|proton).*" }   # UNVERIFIED: winepulse reports the .exe or "wine-preloader"
profile = "spatial"
[[routing.rule]]
match = { "application.process.binary" = "~(wine64?-preloader|wineserver|.*\\.exe)$" }   # UNVERIFIED
profile = "spatial"
[[routing.rule]]
match = { "node.name" = "~^(steam_app_|alsa_playback\\.).*" }   # UNVERIFIED: depends on the audio backend
profile = "spatial"
```
After every rules change run `hrtfctl routing print > ~/.config/wireplumber/wireplumber.conf.d/61-hrtf-routing-rules.conf`
(the Lua script cannot read hrtf.toml; `hrtfctl routing print` renders the rules to that snippet) and restart WirePlumber.
For per-game use without rules, `hrtfctl run -- %command%` (README) does not need any of this.

## Install (manual; the repo installs nothing)
```sh
mkdir -p ~/.local/share/wireplumber/scripts ~/.config/wireplumber/wireplumber.conf.d
cp wireplumber/scripts/hrtf-routing.lua ~/.local/share/wireplumber/scripts/
cp wireplumber/wireplumber.conf.d/60-hrtf-routing.conf ~/.config/wireplumber/wireplumber.conf.d/
hrtfctl routing print > ~/.config/wireplumber/wireplumber.conf.d/61-hrtf-routing-rules.conf
systemctl --user restart wireplumber      # also after every change of the rules (re-run the print line first)
```
Check: `journalctl --user -u wireplumber | grep hrtf-routing` (rules loaded, one `spatial: <stream> -> hrtf.sink` line per routed
stream; `WIREPLUMBER_DEBUG=3` for the info lines). Uninstall: delete the three files, restart wireplumber.

## Behaviour / safety
- Node not running: every stream follows the normal policy (default sink); when it starts, matching streams are re-routed.
- The node's own output stream (`<sink>.output`, same `node.link-group`) is never routed to the sink: no loop.
- Do not use `hrtfctl on` together with routing: it makes the node the default sink, so `bypass` streams would land on it too.
  Start the service (`systemctl --user start hrtf-linux`) and let the rules decide; `--target @previous` needs `hrtfctl on`'s state
  file, so set `[node] target = "<real sink name>"` in hrtf.toml and drop `--target @previous` from the unit instead.
- Broken `hrtf.routing` config: logged as a warning, routing is disabled (streams unaffected).
