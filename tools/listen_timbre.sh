#!/usr/bin/env bash
# Timbre A/B: plays the original, then the HRTF render at pinna_strength 1.0 (today), 0.6 and 0.3 (softer pinna notch), through your
# CURRENT default sink with pw-cat. Pre-rendered files in evidence/listen/timbre/. Rendered with --upmix-mode relocate so the HRTF is always applied.
# usage: tools/listen_timbre.sh [footsteps_dry|noise_pan_left60]      (default footsteps_dry)
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"; d="$here/evidence/listen/timbre"; b="${1:-footsteps_dry}"
play() { echo "$1"; pw-cat --playback "$2"; sleep 0.8; }
play "A = original (no HRTF)"            "$d/$b.wav"
play "B = HRTF, pinna_strength 1.0 (today)" "$d/${b}__s1.0.wav"
play "C = HRTF, pinna_strength 0.6"        "$d/${b}__s0.6.wav"
play "D = HRTF, pinna_strength 0.3"        "$d/${b}__s0.3.wav"
echo "Tell me which of B/C/D sounds best, and whether C or D lose the sense of direction."
