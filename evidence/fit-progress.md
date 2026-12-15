# hrtfctl fit progress (2026-11-08)
- DONE: crates/hrtf-cli/src/fit.rs (search state machine, stimuli, level matching, in-process render + cache, Player/Input traits, config merge/backup/reset, JSON result, CLI dispatch in main.rs), unit + scripted end-to-end tests (fake Player), USING.md section, README link, D-170/D-171.
- NOT DONE / NOT VERIFIED: real `pw-cat` playback and `wpctl` sink-name parsing on the owner's system (never run by the agent); listening quality of the stimuli (footstep spectrum, music clip); Opus review; `Ctrl-C` leaves a stale $XDG_RUNTIME_DIR/hrtf-fit (cleaned at the next start).
- IN PROGRESS: nothing.

## Opus review fixes (2026-11-08) - DONE
- A/B order random (clock) when interactive; T3 and the synth trial confirmed in both orders (D-172); position-bias tests (always 1 / always 2 end at defaults for 300 seeds; random answers move ~21% of aspect runs).
- synth warning text, skipped for upmix=false / passthrough; hrtf.sink guard; verified merge (re-parse + equality, manual-paste path for unsupported shapes); safe write (fsync, mode, symlink, read-only, rotation 5); stimuli follow the node's config parsing (copy + parity test against hrtf-pw as dev-dependency).
- NOT DONE: K-weighted loudness. Still unverified: real pw-cat/wpctl on the owner's system.

## Fit/run fixes (2026-11-08) - DONE
- D-190 lean rule in ContSearch (lean + 's' at T3a + small move -> swapped-order T3b decides); owner log regression test -> pinna_strength 0.65 only. D-191 no-op save skipped, only differing keys written. D-192 `hrtfctl run -- NAME=value cmd` (names-only logging). Tests in fit.rs / run.rs.
