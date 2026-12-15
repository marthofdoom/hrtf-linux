#!/bin/bash
# SPDX-License-Identifier: MIT
# real_captures.sh - layout=auto on the owner's real captures (read-only), offline. Scratch in /tmp/hlg/auto, removed at the end.
# usage: bash evidence/auto/real_captures.sh   (from the repo root, after cargo build --release -p hrtf-cli)
set -u
C=${CAPTURE_DIR:-$HOME/.local/state/hrtf-linux/capture}; H=target/release/hrtfctl; O=/tmp/hlg/auto/real
mkdir -p "$O"; trap 'rm -rf "$O"' EXIT
r() { "$H" render --layout "$1" "$2" "$3" 2>&1 | grep -E "detected:|transitions:|output peak:" | sed 's/^/    /'; }
python3 - "$C" "$O" <<'PY'
import sys, numpy as np
sys.path.insert(0, "tools")
from m2_compare import read_wav, write_wav
c, o = sys.argv[1:]
a, fs = read_wav(f"{c}/20261214-112102-101-FL_FR_FC_LFE_RL_RR.wav")
bad = np.flatnonzero(a[:, 0] != a[:, 4])
print(f"stream 101: FL != RL on {len(bad)} samples, {bad[0]/fs:.4f}-{bad[-1]/fs:.4f} s (one 256-sample capture glitch on FL); FR != RR on {int((a[:,1]!=a[:,5]).sum())}")
rep = a.copy(); rep[bad, 0] = rep[bad, 4]
write_wav(f"{o}/r101.wav", rep, fs); write_wav(f"{o}/r101st.wav", rep[:, :2], fs)
b, _ = read_wav(f"{c}/20261214-112102-81-FL_FR_FC_LFE_RL_RR.wav")
n = min(len(a), len(b)); write_wav(f"{o}/mix.wav", a[:n] + b[:n], fs)
PY
echo "== BioShock 5.1, main stream (81)"; r auto "$C/20261214-112102-81-FL_FR_FC_LFE_RL_RR.wav" "$O/a81.wav"
"$H" render --layout 5.1 "$C/20261214-112102-81-FL_FR_FC_LFE_RL_RR.wav" "$O/f81.wav" 2>/dev/null
echo "== second stream (101) as captured"; r auto "$C/20261214-112102-101-FL_FR_FC_LFE_RL_RR.wav" "$O/a101.wav"
echo "== second stream (101), glitch repaired (FL := RL on those samples)"; r auto "$O/r101.wav" "$O/ar101.wav"
"$H" render --layout stereo "$O/r101st.wav" "$O/sr101.wav" 2>/dev/null
cmp -s "$O/ar101.wav" "$O/sr101.wav" && echo "    auto == stereo render of its FL/FR: bit-identical" || echo "    DIFFERS from the stereo render"
echo "== both streams summed (what the sink gets)"; r auto "$O/mix.wav" "$O/amix.wav"
"$H" render --layout 5.1 "$O/mix.wav" "$O/fmix.wav" 2>/dev/null
for f in "$C"/*-FL_FR.wav; do
    echo "== stereo capture $(basename "$f")"; r auto "$f" "$O/a.wav"; "$H" render --layout stereo "$f" "$O/s.wav" 2>/dev/null
    cmp -s "$O/a.wav" "$O/s.wav" && echo "    auto == layout stereo: bit-identical" || echo "    DIFFERS from layout stereo"
done
python3 - "$O" <<'PY'
import sys, numpy as np
sys.path.insert(0, "tools")
from m2_compare import read_wav
o = sys.argv[1]
for name, t0 in (("81", 27.157), ("mix", 5.536)):
    a, fs = read_wav(f"{o}/a{name}.wav"); f, _ = read_wav(f"{o}/f{name}.wav")
    p = int(t0 * fs); t = p + int(1.2 * fs)
    print(f"{name}: auto vs fixed 5.1 from {t/fs:.2f} s to the end: identical = {np.array_equal(a[t:], f[t:])}")
    d = np.abs(np.diff(a[:, 0], 2)); w = int(0.2 * fs)
    print(f"    |2nd difference| max, left ear: 0.2 s before the change {d[p-w:p].max():.4g}, the 40 ms fade {d[p:p+1920].max():.4g}, 0.2 s after it {d[p+1920:p+1920+w].max():.4g}")
PY
