#!/usr/bin/env bash
# A/B listening helper (offline, plays through your CURRENT default sink with pw-cat; does not touch PipeWire config).
# usage: tools/listen.sh in.wav [relocate|auto|passthrough]
# Plays the original first, then the HRTF render, pausing between. Output level is neutral by design (D-016).
set -euo pipefail
in="${1:?usage: listen.sh in.wav [auto|relocate|passthrough]}"; mode="${2:-auto}"
here="$(cd "$(dirname "$0")/.." && pwd)"; out="${TMPDIR:-/tmp}/hrtf_listen_$(basename "${in%.wav}")_$mode.wav"
"$here/target/release/hrtfctl" render --layout stereo --upmix-mode "$mode" "$in" "$out" >/dev/null
echo "A = original"; pw-cat --playback "$in"
sleep 0.7
echo "B = HRTF ($mode)"; pw-cat --playback "$out"
