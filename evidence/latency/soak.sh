#!/bin/bash
# soak.sh Q B SECONDS: stereo independent pink-ish noise -> hrtf (wet, default synth) -> hlg.null; pw-top ERR + node dsp load
S=$(cd "$(dirname "$0")" && pwd); . $S/env.sh
ROOT=/mnt/gaming/modlists/Projects/hrtf-linux
Q=$1 B=$2 SECS=$3
W=$ISO/work/soak-$Q-$B; mkdir -p $W
sed "s/^block = .*/block = $B/" $ROOT/config/hrtf.toml >$W/hrtf.toml
pw-metadata -n settings 0 clock.force-quantum $Q >/dev/null
[ -f $ISO/work/noise.wav ] || python3 - $ISO/work/noise.wav <<'P'
import sys, numpy as np, wave
r = np.random.default_rng(1); n = 48000 * 130
x = r.standard_normal((n, 2)) * 0.1
w = wave.open(sys.argv[1], "wb"); w.setnchannels(2); w.setsampwidth(2); w.setframerate(48000)
w.writeframes((np.clip(x, -1, 1) * 32767).astype("<i2").tobytes()); w.close()
P
PIDS=()
$ROOT/target/release/hrtf-pw --config $W/hrtf.toml --name hlg.hrtf --description hlghrtf --layout stereo --target hlg.null \
    --socket $ISO/run/h.sock >$W/node.log 2>&1 & PIDS+=($!)
for _ in $(seq 50); do pw-link -i 2>/dev/null | grep -q '^hlg.hrtf:playback_FL' && break; sleep 0.1; done
sleep 1.5
ctl() { python3 -c 'import socket,sys
s=socket.socket(socket.AF_UNIX); s.settimeout(2); s.connect(sys.argv[1]); s.sendall((sys.argv[2]+"\n").encode())
print(s.makefile().readline().strip())' $ISO/run/h.sock "$1"; }
pw-cat --playback -P '{ node.name = hlg.src node.autoconnect = false }' $ISO/work/noise.wav & PIDS+=($!)
for _ in $(seq 50); do pw-link -o 2>/dev/null | grep -q '^hlg.src:output_FL' && break; sleep 0.02; done
pw-link hlg.src:output_FL hlg.hrtf:playback_FL; pw-link hlg.src:output_FR hlg.hrtf:playback_FR
sleep 2; ctl status >$W/st0.json
timeout $((SECS+5)) pw-top -b -n $((SECS-3)) >$W/top.txt 2>/dev/null
ctl status >$W/st1.json
for p in "${PIDS[@]}"; do kill $p 2>/dev/null; done; sleep 0.5; for p in "${PIDS[@]}"; do kill -9 $p 2>/dev/null; done
python3 - $W $Q $B $SECS <<'P'
import sys, json
W, Q, B, T = sys.argv[1:]
a, b = json.load(open(W + "/st0.json")), json.load(open(W + "/st1.json"))
errs = {}
for line in open(W + "/top.txt"):
    f = line.split()
    if len(f) > 9 and f[0] in "RIS" and f[1].isdigit():
        name = f[-1]; errs.setdefault(name, []).append(int(f[8]) if f[8].isdigit() else 0)
e = {k: v[-1] - v[0] for k, v in errs.items() if v and ("hlg" in k)}
print(f"q={Q} B={B} {T}s: node quantum {b.get('quantum')} adapter {b.get('adapter_latency_samples')} dsp_load avg {b.get('dsp_load_avg_pct')} % "
      f"max {b.get('dsp_max_us')} us; cycles {b.get('cycles',0)-a.get('cycles',0)} transitional {b.get('transitional',0)-a.get('transitional',0)} "
      f"no_input {b.get('no_input',0)-a.get('no_input',0)}; pw-top ERR delta {e}")
P
