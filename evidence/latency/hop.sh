#!/bin/bash
# hop.sh Q B MODE [SECONDS]: latency added by the hrtf path vs a direct link, same source, same recorder, same cycle.
# MODE = bypass | wet. Source ch FL -> rec FL directly; source ch FR -> hrtf.sink FL -> hrtf.output FL -> rec FR.
# Prints per-impulse offset (samples) rec FR - rec FL and the node status (quantum, adapter latency, xruns).
S=$(cd "$(dirname "$0")" && pwd); . $S/env.sh
ROOT=/mnt/gaming/modlists/Projects/hrtf-linux
Q=$1 B=$2 MODE=$3 SECS=${4:-4}
W=$ISO/work/hop-$Q-$B-$MODE; mkdir -p $W
sed "s/^block = .*/block = $B/" $ROOT/config/hrtf.toml >$W/hrtf.toml
pw-metadata -n settings 0 clock.force-quantum $Q >/dev/null
python3 - $W/src.wav $SECS <<'EOF'
import sys, numpy as np, wave
n = int(48000 * float(sys.argv[2])); x = np.zeros((n, 2), np.float32)
for k, t in enumerate(range(4800, n - 4800, 9601)): x[t, :] = 0.5   # 200 ms apart, never block aligned
w = wave.open(sys.argv[1], "wb"); w.setnchannels(2); w.setsampwidth(2); w.setframerate(48000)
w.writeframes((x * 32767).astype("<i2").tobytes()); w.close()
EOF
PIDS=()
$ROOT/target/release/hrtf-pw --config $W/hrtf.toml --name hlg.hrtf --description hlghrtf --layout stereo --target none \
    --socket $ISO/run/h.sock >$W/node.log 2>&1 & PIDS+=($!)
for _ in $(seq 50); do pw-link -i 2>/dev/null | grep -q '^hlg.hrtf:playback_FL' && break; sleep 0.1; done
sleep 1.5
ctl() { python3 -c 'import socket,sys
s=socket.socket(socket.AF_UNIX); s.settimeout(2); s.connect(sys.argv[1]); s.sendall((sys.argv[2]+"\n").encode())
print(s.makefile().readline().strip())' $ISO/run/h.sock "$1"; }
[ $MODE = bypass ] && ctl "bypass on" >/dev/null
pw-record -P '{ node.name = hlg.rec node.autoconnect = false }' --format f32 --rate 48000 --channels 2 $W/rec.wav >/dev/null 2>&1 & PIDS+=($!)
for _ in $(seq 50); do pw-link -i 2>/dev/null | grep -q '^hlg.rec:input_FL' && break; sleep 0.1; done
pw-link hlg.null:monitor_FL hlg.rec:input_FL; pw-link hlg.null:monitor_FR hlg.rec:input_FR
pw-link hlg.hrtf.output:output_FL hlg.null:playback_FR
pw-cat --playback -P '{ node.name = hlg.src node.autoconnect = false }' $W/src.wav & SRC=$!; PIDS+=($SRC)
for _ in $(seq 50); do pw-link -o 2>/dev/null | grep -q '^hlg.src:output_FL' && break; sleep 0.02; done
pw-link hlg.src:output_FL hlg.null:playback_FL; pw-link hlg.src:output_FR hlg.hrtf:playback_FL
sleep 1.5; ASYNC=$(pw-dump 2>/dev/null | python3 -c 'import json,sys; print(" ".join(sorted(set(str((o.get("info",{}).get("props",{}) or {}).get("node.name")) for o in json.load(sys.stdin) if o.get("type","").endswith("Node") and str((o.get("info",{}).get("props",{}) or {}).get("node.async","")).lower()=="true"))))'); wait $SRC; sleep 0.3
ctl status >$W/status.json
pw-dump 2>/dev/null | python3 -c '
import json,sys
for o in json.load(sys.stdin):
  p=o.get("info",{}).get("props",{}) or {}
  if o.get("type","").endswith("Link") and p.get("link.async"): print("  async link", p.get("link.output.node"), "->", p.get("link.input.node"))
  if o.get("type","").endswith("Node") and str(p.get("node.async","")).lower()=="true": print("  async node", p.get("node.name"))
' >$W/async.txt
for p in "${PIDS[@]}"; do kill -INT $p 2>/dev/null; done; sleep 0.5
for p in "${PIDS[@]}"; do kill -9 $p 2>/dev/null; done
python3 - $W/rec.wav $W/status.json $Q $B $MODE <<'EOF'
import sys, json, numpy as np, wave
sys.path.insert(0, "/mnt/gaming/modlists/Projects/hrtf-linux/tools"); import m2_compare as c
y, _ = c.read_wav(sys.argv[1])
def onsets(v, rel):
    th = rel * np.max(np.abs(v)); idx = np.nonzero(np.abs(v) > th)[0]; out = []
    for i in idx:
        if not out or i - out[-1] > 4000: out.append(i)
    return out
a = onsets(y[:, 0], 0.5); b = onsets(y[:, 1], 0.1)
d = [bb - aa for aa, bb in zip(a, b)] if len(a) == len(b) else None
st = json.load(open(sys.argv[2])) if open(sys.argv[2]).read().strip() else {}
print(f"q={sys.argv[3]} B={sys.argv[4]} {sys.argv[5]}: impulses {len(a)}/{len(b)} offset(samples) "
      f"{sorted(set(d)) if d else 'MISMATCH'}  node: quantum {st.get('quantum')} adapter {st.get('adapter_latency_samples')}")
EOF
echo "  async nodes: $ASYNC"
