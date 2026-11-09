#!/bin/bash
# SPDX-License-Identifier: MIT
# usage: tools/m2_xrun_baseline.sh OUTDIR [SECONDS]   (isolated nodes only, like m2_node_test.sh)
# xrun baseline: PipeWire's own pw-loopback (same Audio/Sink + playback shape) vs hrtf-pw, q=128, isolated nodes.
M=$1; T=${2:-120}; ROOT=/mnt/gaming/modlists/Projects/hrtf-linux
PIDS=(); cleanup(){ for p in "${PIDS[@]}"; do kill $p 2>/dev/null; done; sleep 0.5; PIDS=(); }; trap cleanup EXIT
mkdir -p $M && python3 $ROOT/tools/make_test_signals.py $M/sig >/dev/null && python3 $ROOT/tools/m2_compare.py pad $M/sig/pan_sweep_stereo.wav $M/in.wav 1
one() { # one NAME
  local n=$1
  pw-record -P "{ node.name = $n.rec node.autoconnect = false }" --format f32 --channels 2 /dev/null >/dev/null 2>&1 & PIDS+=($!)
  sleep 1; pw-link $n.output:output_FL $n.rec:input_FL; pw-link $n.output:output_FR $n.rec:input_FR
  ( end=$((SECONDS+T)); while [ $SECONDS -lt $end ]; do pw-link -i | grep -q "^$n:playback_FL" || break
    pw-cat --playback -P '{ node.dont-fallback = true node.dont-reconnect = true }' --target $n $M/in.wav; done ) & PIDS+=($!)
  sleep 2; pw-top -b -n $((T-4)) > $M/$n.top 2>&1; uptime
  echo "$n: ERR (first, last sample):"; grep -E " $n(\.output)?$" $M/$n.top | awk '{print $9, $NF}' | sort -k2 | awk '{a[$2]=a[$2]" "$1} END{for(k in a){split(a[k],v," "); print "  ",k, v[1], "->", v[length(v)]}}'
  grep -E " pw-cat$" $M/$n.top | awk '{print $9}' | sort -n | tail -1 | sed 's/^/   pw-cat ERR max /'
  cleanup
}
pw-loopback -n hrtf.test.base --capture-props='{ media.class = Audio/Sink node.name = hrtf.test.base node.force-quantum = 128 priority.session = 1 }' \
  --playback-props='{ node.name = hrtf.test.base.output node.autoconnect = false node.force-quantum = 128 }' >/dev/null 2>&1 & PIDS+=($!)
sleep 1; one hrtf.test.base
$ROOT/target/release/hrtf-pw --config $ROOT/config/hrtf.toml --name hrtf.test.node --target none --socket $XDG_RUNTIME_DIR/hrtf-test-node.sock --force-quantum 128 > $M/node.log 2>&1 & PIDS+=($!)
sleep 1; one hrtf.test.node
