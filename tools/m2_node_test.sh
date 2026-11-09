#!/bin/bash
# SPDX-License-Identifier: MIT
# m2_node_test.sh - isolated end-to-end test of the hrtf-pw node on a running PipeWire.
#
# Touches ONLY nodes it creates: a test sink (unique name, low priority, never default),
# its output stream with node.autoconnect=false (linked by pw-link to a pw-record that is
# also autoconnect=false), and pw-cat with an explicit --target + node.dont-fallback (it
# can never fall back to the real default sink). No default sink / metadata / settings
# change; nothing is linked to hardware, so the graph is driven by PipeWire's Dummy-Driver.
# Everything is torn down on exit.
#
# usage: tools/m2_node_test.sh OUTDIR [QUANTUM ...]      (default quanta: 128 256 64)
# env:   SOAK_SECONDS=N  additionally run an N-second soak per quantum (stereo noise loop,
#                        pw-top + getrusage sampled), e.g. SOAK_SECONDS=600
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${1:?outdir}
shift
QUANTA=${*:-128 256 64}
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
BIN="$ROOT/target/release/hrtf-pw"
CTL="$ROOT/target/release/hrtfctl"
CMP="python3 $ROOT/tools/m2_compare.py"
SOCKDIR=${XDG_RUNTIME_DIR:-/tmp}/hrtf-linux-test-$$ # sun_path is 108 bytes
mkdir -p "$SOCKDIR"
PIDS=()
cleanup() {
    for p in "${PIDS[@]}"; do kill "$p" 2>/dev/null; done
    sleep 0.3
    for p in "${PIDS[@]}"; do kill -9 "$p" 2>/dev/null; done
    PIDS=()
}
trap 'cleanup; rm -rf "$SOCKDIR"' EXIT INT TERM

[ -x "$BIN" ] && [ -x "$CTL" ] || { echo "build first: cargo build --release" >&2; exit 2; }

# Signals (deterministic), padded with 1 s of silence.
python3 "$ROOT/tools/make_test_signals.py" "$OUT/sig" >/dev/null || exit 2
$CMP pad "$OUT/sig/pan_sweep_stereo.wav" "$OUT/stereo.wav" 1
$CMP pad "$OUT/sig/noise_7_1.wav" "$OUT/s71.wav" 1
$CMP pad "$OUT/sig/clicks_stereo.wav" "$OUT/clicks.wav" 1

ctl() { # ctl SOCKET REQUEST
    python3 -c 'import socket,sys
s=socket.socket(socket.AF_UNIX); s.settimeout(2); s.connect(sys.argv[1]); s.sendall((sys.argv[2]+"\n").encode())
print(s.makefile().readline().strip())' "$1" "$2"
}

start_node() { # start_node NAME LAYOUT QUANTUM LOG
    "$BIN" --config "$ROOT/config/hrtf.toml" --name "$1" --description "hrtf test $1" \
        --layout "$2" --target none --socket "$SOCKDIR/$1.sock" --force-quantum "$3" >"$4" 2>&1 &
    PIDS+=($!)
    for _ in $(seq 50); do
        pw-link -i 2>/dev/null | grep -q "^$1:playback_FL$\|^$1:playback_MONO$" && return 0
        sleep 0.1
    done
    echo "node $1 did not appear" >&2
    return 1
}

start_rec() { # start_rec NAME FILE  -> rec node hrtf.test.rec.$NAME: FL=monitor ch0, RL/RR=output L/R (ch 2/3)
    pw-record -P "{ node.name = hrtf.test.rec.$1 node.autoconnect = false }" --format f32 --rate 48000 \
        --channels 4 --channel-map FL,FR,RL,RR "$2" >/dev/null 2>&1 &
    PIDS+=($!)
    for _ in $(seq 50); do
        pw-link -i 2>/dev/null | grep -q "^hrtf.test.rec.$1:input_FL$" && break
        sleep 0.1
    done
    local mon
    mon=$(pw-link -o | grep "^$1:monitor_" | head -1)
    pw-link "$mon" "hrtf.test.rec.$1:input_FL" &&
        pw-link "$1.output:output_FL" "hrtf.test.rec.$1:input_RL" &&
        pw-link "$1.output:output_FR" "hrtf.test.rec.$1:input_RR"
}

play() { # play NAME FILE CHANNELMAP
    pw-link -i | grep -q "^$1:playback_" || { echo "target $1 missing, not playing" >&2; return 1; }
    pw-cat --playback -P '{ node.dont-fallback = true node.dont-reconnect = true }' \
        --target "$1" --channel-map "$3" "$2"
}

run_case() { # run_case TAG LAYOUT FILE CHANNELMAP QUANTUM RENDER_LAYOUT
    local tag=$1 layout=$2 file=$3 cmap=$4 q=$5 rl=$6
    local name="hrtf.test.$tag"
    local d="$OUT/$tag-q$q"
    mkdir -p "$d"
    start_node "$name" "$layout" "$q" "$d/node.log" || { cleanup; return 1; }
    sleep 1.5 # engine build
    start_rec "$name" "$d/rec.wav" || { cleanup; return 1; }
    sleep 0.3
    play "$name" "$file" "$cmap"
    sleep 0.5
    ctl "$SOCKDIR/$name.sock" status >"$d/status.json"
    # bypass check: toggle on, play again, must be the plain downmix (bit-exact for stereo)
    cleanup
    "$CTL" render --layout "$rl" --block 128 "$file" "$d/ref.wav" >"$d/render.log" 2>&1
    $CMP compare "$file" "$d/rec.wav" "$d/ref.wav" "$d/report.json" >/dev/null
    local rc=$?
    if [ $rc -eq 1 ] && [ "$rl" = stereo ] &&
        [ $((q % 128)) -ne 0 ]; then
        # The stereo upmix is block-adaptive (not LTI): its output depends on where the
        # input starts within the core's 128-sample block grid. With q % B != 0 the
        # stream can start at any multiple of gcd(q, B); search that phase offline.
        local g=$q b=128 t
        while [ $b -ne 0 ]; do t=$((g % b)); g=$b; b=$t; done
        for ((ph = g; ph < 128; ph += g)); do
            $CMP shift "$file" "$d/in_ph.wav" "$ph"
            "$CTL" render --layout "$rl" --block 128 "$d/in_ph.wav" "$d/ref_ph.wav" >/dev/null 2>&1
            $CMP shift "$d/ref_ph.wav" "$d/ref_ph.wav" "-$ph"
            $CMP compare "$file" "$d/rec.wav" "$d/ref_ph.wav" "$d/report.json" >/dev/null
            rc=$?
            if [ $rc -ne 1 ]; then
                echo "    [$tag q=$q] block phase of the stream start: $ph samples"
                break
            fi
        done
        rm -f "$d/in_ph.wav"
    fi
    echo "$tag q=$q: $(python3 -c 'import json,sys;r=json.load(open(sys.argv[1]));print({k:r.get(k) for k in ["pass","pass_until_drop","monitor_discontinuities","added_latency_samples","null_residual_db_re_peak","bit_exact_vs_render","level_L_vs_render_db","level_R_vs_render_db","level_L_vs_plain_db","level_R_vs_plain_db","monitor_bit_exact","error"]})' "$d/report.json")"
    grep -E "WARN|ERROR" "$d/node.log" | sed "s/^/    [$tag q=$q] /" | head -5
}

bypass_case() { # stereo bypass must be a bit-exact passthrough
    local q=$1 name="hrtf.test.bypass" d="$OUT/bypass-q$1"
    mkdir -p "$d"
    start_node "$name" stereo "$q" "$d/node.log" || { cleanup; return 1; }
    sleep 1.5
    ctl "$SOCKDIR/$name.sock" "bypass on" >"$d/ctl.txt"
    start_rec "$name" "$d/rec.wav" || { cleanup; return 1; }
    sleep 0.3
    play "$name" "$OUT/stereo.wav" FL,FR
    sleep 0.5
    ctl "$SOCKDIR/$name.sock" status >"$d/status.json"
    cleanup
    python3 - "$OUT/stereo.wav" "$d/rec.wav" "$q" <<'EOF'
import sys, numpy as np, importlib.util, os
spec = importlib.util.spec_from_file_location("c", os.path.join(os.environ["ROOT"], "tools/m2_compare.py"))
c = importlib.util.module_from_spec(spec); spec.loader.exec_module(c)
x, _ = c.read_wav(sys.argv[1]); y, _ = c.read_wav(sys.argv[2])
m = c.onset(y[:, 0]); o = c.onset(y[:, 2]); xo = c.onset(x[:, 0])
s = m - xo; lat = o - m
seg = y[s + lat:s + lat + len(x), 2:4]
print(f"bypass q={sys.argv[3]}: latency {lat} samples, bit-exact passthrough: {len(seg) == len(x) and np.array_equal(seg, x)}")
EOF
}

export ROOT
for q in $QUANTA; do
    run_case stereo stereo "$OUT/stereo.wav" FL,FR "$q" stereo
    run_case s71 7.1 "$OUT/s71.wav" FL,FR,FC,LFE,RL,RR,SL,SR "$q" 7.1
    run_case clicks stereo "$OUT/clicks.wav" FL,FR "$q" stereo
    bypass_case "$q"
done

if [ -n "${SOAK_SECONDS:-}" ]; then
    for q in $QUANTA; do
        name="hrtf.test.soak"
        d="$OUT/soak-q$q"
        mkdir -p "$d"
        start_node "$name" stereo "$q" "$d/node.log" || { cleanup; continue; }
        NODEPID=${PIDS[-1]}
        sleep 1.5
        pw-record -P "{ node.name = hrtf.test.rec.soak node.autoconnect = false }" --format f32 \
            --channels 2 /dev/null >/dev/null 2>&1 &
        PIDS+=($!)
        sleep 0.5
        pw-link "$name.output:output_FL" "hrtf.test.rec.soak:input_FL"
        pw-link "$name.output:output_FR" "hrtf.test.rec.soak:input_FR"
        ( end=$((SECONDS + SOAK_SECONDS)); while [ $SECONDS -lt $end ]; do
            play "$name" "$OUT/stereo.wav" FL,FR || break; done ) &
        PIDS+=($!)
        t0=$(awk '{print $14+$15}' /proc/$NODEPID/stat)
        s0=$SECONDS
        pw-top -b -n $((SOAK_SECONDS + 2)) >"$d/pw-top.txt" 2>&1 &
        PIDS+=($!)
        sleep "$SOAK_SECONDS"
        ctl "$SOCKDIR/$name.sock" status >"$d/status.json"
        t1=$(awk '{print $14+$15}' /proc/$NODEPID/stat)
        tck=$(getconf CLK_TCK)
        echo "soak q=$q: ${SOAK_SECONDS}s, process CPU $(python3 -c "print(round(($t1-$t0)/$tck/($SECONDS-$s0)*100,3))") % of one core (utime+stime, all threads)" | tee "$d/cpu.txt"
        grep -E "hrtf.test.soak" "$d/pw-top.txt" | awk '{print $1,$2,$3,$4,$5,$6,$9,$NF}' | sort | uniq -c | sort -rn | head -6 >"$d/pw-top-summary.txt"
        python3 -c 'import json,sys;r=json.load(open(sys.argv[1]));print("  status:",{k:r[k] for k in ["cycles","quantum","adapter_latency_samples","no_input","no_output","transitional","oversize","fatal_events","dsp_load_avg_pct","dsp_max_us","nonfinite_input_blocks"]})' "$d/status.json"
        echo "  pw-top ERR column max for our nodes: $(grep -E 'hrtf.test.soak' "$d/pw-top.txt" | awk '{print $9}' | sort -n | tail -1)"
        cleanup
    done
fi
