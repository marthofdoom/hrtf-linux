#!/bin/bash
# same as hop.sh but the "effect" is pw-loopback (module-loopback) or a filter-chain copy: inherent cost of the 2-stream pattern
S=$(cd "$(dirname "$0")" && pwd); . $S/env.sh
Q=$1 KIND=$2
W=$ISO/work/hopl-$Q-$KIND; mkdir -p $W
pw-metadata -n settings 0 clock.force-quantum $Q >/dev/null
python3 - $W/src.wav <<'P'
import sys, numpy as np, wave
n = 48000*3; x = np.zeros((n, 2), np.float32)
for t in range(4800, n - 4800, 9601): x[t, :] = 0.5
w = wave.open(sys.argv[1], "wb"); w.setnchannels(2); w.setsampwidth(2); w.setframerate(48000)
w.writeframes((x * 32767).astype("<i2").tobytes()); w.close()
P
PIDS=()
if [ $KIND = loopback ]; then
  pw-loopback -n hlg.lb --capture-props='{ media.class=Audio/Sink node.name=hlg.fx audio.position=[FL FR] }' \
     --playback-props='{ node.name=hlg.fx.output node.autoconnect=false audio.position=[FL FR] }' >$W/lb.log 2>&1 & PIDS+=($!)
else
  cat >$W/fc.conf <<'C'
context.modules = [ { name = libpipewire-module-filter-chain args = {
  node.description = "copy" filter.graph = { nodes = [ { type = builtin name = c1 label = copy } { type = builtin name = c2 label = copy } ]
    inputs = [ "c1:In" "c2:In" ] outputs = [ "c1:Out" "c2:Out" ] }
  capture.props = { node.name = hlg.fx media.class = Audio/Sink audio.position = [ FL FR ] }
  playback.props = { node.name = hlg.fx.output node.autoconnect = false audio.position = [ FL FR ] } } } ]
C
  pipewire -c $W/fc.conf >$W/fc.log 2>&1 & PIDS+=($!)
fi
for _ in $(seq 50); do pw-link -i 2>/dev/null | grep -q '^hlg.fx:playback_FL' && break; sleep 0.1; done
pw-record -P '{ node.name = hlg.rec node.autoconnect = false }' --format f32 --rate 48000 --channels 2 $W/rec.wav >/dev/null 2>&1 & PIDS+=($!)
for _ in $(seq 50); do pw-link -i 2>/dev/null | grep -q '^hlg.rec:input_FL' && break; sleep 0.1; done
pw-link hlg.fx.output:output_FL hlg.rec:input_FR
pw-cat --playback -P '{ node.name = hlg.src node.autoconnect = false }' $W/src.wav & SRC=$!; PIDS+=($SRC)
for _ in $(seq 50); do pw-link -o 2>/dev/null | grep -q '^hlg.src:output_FL' && break; sleep 0.02; done
pw-link hlg.src:output_FL hlg.rec:input_FL; pw-link hlg.src:output_FR hlg.fx:playback_FL
sleep 1; pw-dump 2>/dev/null | python3 -c '
import json,sys
for o in json.load(sys.stdin):
  p=o.get("info",{}).get("props",{}) or {}
  if o.get("type","").endswith("Link") and p.get("link.async"): print("  async link", p.get("link.output.node"), "->", p.get("link.input.node"))
  if o.get("type","").endswith("Node") and str(p.get("node.async","")).lower()=="true": print("  async node", p.get("node.name"))
' >$W/async.txt
wait $SRC; sleep 0.3
for p in "${PIDS[@]}"; do kill -INT $p 2>/dev/null; done; sleep 0.5; for p in "${PIDS[@]}"; do kill -9 $p 2>/dev/null; done
python3 - $W/rec.wav $Q $KIND <<'P'
import sys, numpy as np
sys.path.insert(0, "/mnt/gaming/modlists/Projects/hrtf-linux/tools"); import m2_compare as c
y, _ = c.read_wav(sys.argv[1])
def on(v):
    idx = np.nonzero(np.abs(v) > 0.25)[0]; out = []
    for i in idx:
        if not out or i - out[-1] > 4000: out.append(i)
    return out
a, b = on(y[:, 0]), on(y[:, 1])
print(f"q={sys.argv[2]} {sys.argv[3]}: {len(a)}/{len(b)} offset {sorted(set(int(j-i) for i,j in zip(a,b)))}")
P
cat $W/async.txt
