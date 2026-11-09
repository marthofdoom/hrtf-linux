#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Reproduce the M1 evidence: test signals -> hrtfctl render -> numeric binaural analysis,
# plus nulltest and bench. Prints markdown-ish text to stdout; WAVs go to $1 (default
# a fresh temp dir; evidence/*.wav is gitignored if you point it there).
# Usage: tools/m1_evidence.sh [workdir]
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="${1:-$(mktemp -d)}"
mkdir -p "$WORK/sig" "$WORK/out"
H="$ROOT/target/release/hrtfctl"
(cd "$ROOT" && cargo build -q --release -p hrtf-cli)
# Run python from WORK-independent cwd so nothing in WORK can shadow modules.
(cd / && python3 "$ROOT/tools/make_test_signals.py" "$WORK/sig" >/dev/null)
echo "## Renders + numeric binaural analysis (block 128)"
for spec in "pan_sweep_stereo stereo on" "pan_sweep_stereo stereo off" \
            "clicks_stereo stereo on" "tones_7_1 7.1 off" "noise_7_1 7.1 off"; do
  set -- $spec
  out="$WORK/out/$1_upmix-$3.wav"
  echo; echo "### $1 --layout $2 --upmix $3"; echo '```'
  "$H" render --layout "$2" --upmix "$3" --block 128 "$WORK/sig/$1.wav" "$out" 2>&1
  (cd / && python3 "$ROOT/tools/analyze_binaural.py" "$out" "$WORK/sig/$1.json")
  echo '```'
done
echo; echo "## nulltest"; "$H" nulltest
echo; echo "## bench"; "$H" bench --seconds "${BENCH_SECONDS:-5}"
