#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# location_baseline.sh - one-command location-fidelity run (D-028 metric).
#
# Usage: tools/location_baseline.sh OUTDIR [HRTFCTL] [BLOCK]
#   OUTDIR   work dir (signals, renders, results); created
#   HRTFCTL  hrtfctl binary (default: target/release/hrtfctl of this repo; build with
#            `cargo build --release -p hrtf-cli`). Use a binary built from a frozen copy of the tree
#            when other work is changing it.
#   BLOCK    renderer block (default 128)
# Env: HRIR (default data/hrtf/MIT_KEMAR_normal_pinna.hrir), SYSTEMS (default "bypass upmix_on upmix_off"),
#      EXTRA_RENDER_ARGS (appended to every `hrtfctl render`, e.g. future upmix flags), TAG (suffix of system names).
#      PAN_CENTER (default 0.5, D-240): pan image law of the cp_lin pan TARGETS in the manifest; it must equal the
#      renderer's pan_center (to test another value pass both, e.g. PAN_CENTER=1 EXTRA_RENDER_ARGS="--pan-center 1"
#      = the pre-D-240 law and targets).
# Output: OUTDIR/results/<system>.json and OUTDIR/results/report.md (tools/location_eval.py report).
# Regression gate later:  tools/location_eval.py gate --baseline OLD/results/upmix_on.json --candidate NEW/results/upmix_on.json
# Never touches PipeWire: offline renders only.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/.." && pwd)"
out="${1:?usage: $0 OUTDIR [HRTFCTL] [BLOCK]}"
ctl="${2:-$repo/target/release/hrtfctl}"
block="${3:-128}"
hrir="${HRIR:-$repo/data/hrtf/MIT_KEMAR_normal_pinna.hrir}"
systems="${SYSTEMS:-bypass upmix_on upmix_off}"
tag="${TAG:-}"
py="${PYTHON:-python3}"
mkdir -p "$out/renders" "$out/results"

echo "== presentation EQ: impulse through hrtfctl render --layout mono (source at 0,0)"
rate=$("$py" -c "import sys; sys.path.insert(0, '$here'); import hrir_tools as h; print(int(h.load_hrir('$hrir').fs))")
"$py" -c "import numpy as n, scipy.io.wavfile as w; x=n.zeros((int($rate)//2,1),n.float32); x[100,0]=1; w.write('$out/imp_mono.wav',$rate,x)"
"$ctl" render --layout mono --block "$block" --hrir "$hrir" "$out/imp_mono.wav" "$out/imp_mono_out.wav" 2>"$out/imp_mono.log"

echo "== signals"
"$py" "$here/make_game_stereo_signals.py" "$out/sig" --hrir "$hrir" --pres-eq-from "$out/imp_mono_out.wav" \
  --pan-center "${PAN_CENTER:-0.5}"
"$py" "$here/location_eval.py" selftest "$out/sig"

ids=$("$py" -c "import json; print(' '.join(i['id'] for i in json.load(open('$out/sig/manifest.json'))['items']))")
results=()
for sys_ in $systems; do
  name="$sys_$tag"
  case "$sys_" in
    bypass) dir="$out/sig/items" ;;
    upmix_on|upmix_off)
      dir="$out/renders/$name"; mkdir -p "$dir"
      um="${sys_#upmix_}"
      echo "== render $name (block $block)"
      for id in $ids; do
        # shellcheck disable=SC2086
        "$ctl" render --layout stereo --upmix "$um" --block "$block" --hrir "$hrir" ${EXTRA_RENDER_ARGS:-} \
          "$out/sig/items/$id.wav" "$dir/$id.wav" 2>>"$dir/render.log"
      done ;;
    *) echo "unknown system $sys_" >&2; exit 2 ;;
  esac
  "$py" "$here/location_eval.py" eval "$out/sig" "$dir" --system "$name" --json "$out/results/$name.json"
  results+=("$out/results/$name.json")
done
"$py" "$here/location_eval.py" report "${results[@]}" --md "$out/results/report.md" >/dev/null
echo "== done: $out/results/report.md"
