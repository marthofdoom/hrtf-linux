#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Room model A/B listening helper (D-110..D-114; offline; plays through your CURRENT default sink
# with pw-cat; never touches PipeWire config).
#
#   tools/listen_room.sh in.wav [light|medium|open|closed]
#       renders room off + the preset, plays: A = original, B = HRTF anechoic (room off),
#       C = HRTF + room. Default preset: medium. open = light, closed = medium (UNTUNED presets).
#   tools/listen_room.sh --make [OUTDIR]
#       (re)writes the pre-rendered set for the five evidence/listen items into
#       OUTDIR (default evidence/listen/room): <item>__off.wav, __light_open.wav, __medium_closed.wav
#       (16-bit, trimmed to the item + 0.25 s tail). Play any of them with `pw-cat --playback FILE`.
# Output level is neutral by design (D-016): room on vs off within 0.1 dB on these items.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
ctl="${HRTFCTL:-$here/target/release/hrtfctl}"
py="${PYTHON:-python3}"

to16() { # f32 render -> 16-bit WAV trimmed to the input length + 0.25 s
  "$py" - "$1" "$2" "$3" <<'EOF'
import sys, numpy as np, scipy.io.wavfile as w
fs, x = w.read(sys.argv[1]); _, y = w.read(sys.argv[2])
y = y[: len(x) + int(0.25 * fs)].astype(np.float64)
pk = np.abs(y).max()
if pk > 1.0:
    sys.exit(f"{sys.argv[2]}: peak {pk:.3f} > full scale, not converting (no limiter by design)")
w.write(sys.argv[3], fs, np.round(y * 32767).astype(np.int16))
EOF
}

if [[ "${1:-}" == "--make" ]]; then
  out="${2:-$here/evidence/listen/room}"; mkdir -p "$out"
  tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
  for f in "$here"/evidence/listen/*.wav; do
    id="$(basename "${f%.wav}")"
    for spec in "off:off" "light:light_open" "medium:medium_closed"; do
      r="${spec%%:*}"; tag="${spec#*:}"
      "$ctl" render --layout stereo --room "$r" "$f" "$tmp/$id.wav" 2>/dev/null
      to16 "$f" "$tmp/$id.wav" "$out/${id}__${tag}.wav"
    done
    echo "$id"
  done
  exit 0
fi

in="${1:?usage: listen_room.sh in.wav [light|medium|open|closed] | --make [OUTDIR]}"
p="${2:-medium}"
case "$p" in
  open) args=(--headphone open) ;; closed) args=(--headphone closed) ;;
  light|medium) args=(--room "$p") ;; *) echo "preset must be light|medium|open|closed" >&2; exit 2 ;;
esac
base="${TMPDIR:-/tmp}/hrtf_listen_room_$(basename "${in%.wav}")"
"$ctl" render --layout stereo --room off "$in" "${base}_off.wav" >/dev/null 2>&1
"$ctl" render --layout stereo "${args[@]}" "$in" "${base}_$p.wav" >/dev/null 2>&1
echo "A = original";            pw-cat --playback "$in";              sleep 0.7
echo "B = HRTF, room off";      pw-cat --playback "${base}_off.wav";  sleep 0.7
echo "C = HRTF, room $p";       pw-cat --playback "${base}_$p.wav"
