#!/bin/bash
# SPDX-License-Identifier: MIT
# e2e_auto.sh - [node] layout = "auto" (D-250) end to end in an ISOLATED PipeWire + WirePlumber + pipewire-pulse.
# usage: REPO=... BIN=<dir with hrtfctl,hrtf-pw> HLG_DIR=/tmp/hlg/auto/iso bash e2e_auto.sh OUTDIR
set -u
REPO=${REPO:?} BIN=${BIN:?} OUT=${1:?} ISO=${HLG_DIR:-/tmp/hlg/auto/iso}
[ -e "$ISO" ] && { echo "$ISO exists" >&2; exit 2; }
T=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$OUT"; OUT=$(cd "$OUT" && pwd)
mkdir -m 700 -p "$ISO" "$ISO/run/pulse" "$ISO/home" "$ISO/bin" "$ISO/work"
export PYTHONUSERBASE=${PYTHONUSERBASE:-$(python3 -m site --user-base)} REPO_TOOLS=$REPO/tools HLG_ISO=$ISO
export XDG_RUNTIME_DIR=$ISO/run PIPEWIRE_RUNTIME_DIR=$ISO/run PULSE_RUNTIME_PATH=$ISO/run/pulse
export HOME=$ISO/home XDG_CONFIG_HOME=$ISO/home/.config XDG_STATE_HOME=$ISO/home/.state XDG_DATA_HOME=$ISO/home/.local/share
export XDG_CACHE_HOME=$ISO/home/.cache DBUS_SESSION_BUS_ADDRESS=disabled:
unset PIPEWIRE_NODE PULSE_SINK PULSE_SERVER PIPEWIRE_REMOTE PIPEWIRE_CONFIG_DIR HRTF_LINUX_DATA HRTF_LINUX_OFF WAYLAND_DISPLAY
PIDS=()
cleanup() {
    for p in "${PIDS[@]}"; do kill -INT "$p" 2>/dev/null; done; sleep 0.5
    if [ -f "$ISO/nodes.pids" ]; then
        while read -r p; do [ -r /proc/$p/cmdline ] && tr '\0' ' ' </proc/$p/cmdline | grep -q "$BIN/hrtf-pw" && kill "$p" 2>/dev/null; done <"$ISO/nodes.pids"
    fi
    for p in "${PIDS[@]}"; do kill "$p" 2>/dev/null; done; sleep 0.5
    for p in "${PIDS[@]}"; do kill -9 "$p" 2>/dev/null; done
    rm -rf "$ISO"
}
trap cleanup EXIT; trap 'exit 130' INT TERM
cat >"$ISO/bin/systemd-run" <<'STUB'
#!/bin/bash
envs=()
while [ $# -gt 0 ]; do case $1 in --) shift; break ;; -E) envs+=("$2"); shift 2 ;; --unit) shift 2 ;; *) shift ;; esac; done
setsid -f env "${envs[@]}" bash -c 'echo $$ >>"$HLG_ISO/nodes.pids"; exec "$@" >>"$HLG_ISO/node-run.log" 2>&1' _ "$@" </dev/null >/dev/null 2>&1
STUB
printf '#!/bin/bash\n[ "${2:-}" = is-active ] && { echo inactive; exit 3; }\nexit 1\n' >"$ISO/bin/systemctl"
chmod +x "$ISO/bin/systemd-run" "$ISO/bin/systemctl"
export PATH=$ISO/bin:$PATH
mkdir -p "$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d" "$XDG_CONFIG_HOME/hrtf-linux"
echo 'wireplumber.profiles = { main = { hardware.audio = disabled, hardware.bluetooth = disabled, hardware.video-capture = disabled } }' >"$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d/90-iso.conf"
pipewire >"$OUT/pipewire.log" 2>&1 & PIDS+=($!)
for _ in $(seq 50); do pw-cli info 0 >/dev/null 2>&1 && break; sleep 0.1; done
pw-cli info 0 >/dev/null 2>&1 || { echo "pipewire did not start"; exit 2; }
wireplumber >"$OUT/wireplumber.log" 2>&1 & PIDS+=($!)
pipewire-pulse >"$OUT/pipewire-pulse.log" 2>&1 & PIDS+=($!)
pw-cli create-node adapter '{ factory.name=support.null-audio-sink node.name=hlg.null media.class=Audio/Sink object.linger=true audio.position=[FL,FR] priority.session=3000 priority.driver=3000 monitor.channel-volumes=true }' >/dev/null 2>&1
for _ in $(seq 50); do pw-link -i 2>/dev/null | grep -q '^hlg.null:playback_FL' && break; sleep 0.1; done
pw-metadata -n default 0 default.configured.audio.sink '{"name":"hlg.null"}' Spa:String:JSON >/dev/null 2>&1
sleep 1.5

PY="python3 $T/../surround/surr.py"
W=$ISO/work
$PY gen "$W" || exit 2
HRIR=$REPO/data/hrtf/MIT_KEMAR_normal_pinna.hrir
cfg() { printf '[hrtf]\nsofa = "%s"\n[node]\nlayout = "%s"\n' "$HRIR" "$1" >"$XDG_CONFIG_HOME/hrtf-linux/hrtf.toml"; }
st() { python3 -c 'import socket,sys,json
s=socket.socket(socket.AF_UNIX); s.settimeout(2); s.connect(sys.argv[1]); s.sendall(b"status\n"); print(s.makefile().readline().strip())' "$XDG_RUNTIME_DIR/hrtf-linux/hrtf.sink.sock" 2>/dev/null; }
MAP6=front-left,front-right,front-center,lfe,rear-left,rear-right
MAP8=$MAP6,side-left,side-right
render() { "$BIN/hrtfctl" render --layout "$1" --hrir "$HRIR" "$2" "$3" >>"$OUT/render.log" 2>&1; }
rec_start() { pw-record --target hlg.null -P '{ stream.capture.sink=true node.name=hlg.rec }' --format f32 --rate 48000 --channels 2 "$1" >/dev/null 2>&1 & REC=$!; PIDS+=($REC); sleep 1; }
rec_stop() { sleep 0.5; kill -INT $REC 2>/dev/null; wait $REC 2>/dev/null; }
# run NAME REF CMD... : record hlg.null while CMD plays, null against REF
run() { local n=$1 ref=$2; shift 2; rec_start "$W/$n.wav"; "$@" >>"$OUT/play.log" 2>&1; rec_stop
    echo "[$n] null vs offline: $(python3 "$REPO/tools/e2e_compare.py" compare "$W/$n.wav" "$ref" --min-db -60)"; }
pa() { local file=$1 ch=$2 map=$3; shift 3; pacat --raw --format=float32le --rate=48000 --channels=$ch --channel-map=$map "$@" "$file"; }
stream_tap() { # tap the playing stream with capture_game.py and report per-channel peaks
    local tag=$1; rm -rf "$W/cap"; python3 "$REPO/tools/capture_game.py" 5 --delay 1.2 --out "$W/cap" >"$W/cap.log" 2>&1
    sed -n 's/^  /    capture_game: /p' "$W/cap.log" | sed "s#$W/cap/##"
    for f in "$W"/cap/*.wav; do [ -f "$f" ] && echo "    $tag $($PY chan "$f")"; done; }


key() { st | python3 -c 'import json,sys; d=json.load(sys.stdin); print({k:d.get(k) for k in sys.argv[1].split(",")})' "$1"; }
det() { st | python3 -c 'import json,sys; print(json.load(sys.stdin).get("detected"))'; }
wait_det() { for _ in $(seq 40); do [ "$(det)" = "$1" ] && return 0; sleep 0.25; done; return 1; }
probe() { head -c 38400 /dev/zero | env "$@" timeout 5 pacat -v --fix-channels --raw --format=float32le --rate=48000 --channels=2 2>&1 | grep -i 'using sample spec\|connected to device' | sed 's/^/    /'; }

echo "================ layout auto ================"
cfg auto
"$BIN/hrtf-pw" --config "$XDG_CONFIG_HOME/hrtf-linux/hrtf.toml" --target hlg.null >"$OUT/node-auto.log" 2>&1 & NODE=$!; PIDS+=($NODE)
for _ in $(seq 60); do st | grep -q '"state":"running"' && break; sleep 0.2; done
sleep 1
echo "status: $(key state,layout,layout_mode,detected,layout_warning,quantum,adapter_latency_samples)"
echo "pactl: $(pactl list sinks | awk '/Name: hrtf.sink$/{f=1} f&&/Sample Specification|Channel Map/{print} f&&/Channel Map/{exit}' | tr -d '\t' | tr '\n' ' ')"
echo "ports: $(pw-link -i | grep '^hrtf.sink:' | sed 's/.*:playback_//' | tr '\n' ' ')"
echo "probe like winepulse, PULSE_SINK=hrtf.sink (hrtfctl run):"; probe PULSE_SINK=hrtf.sink
pw-metadata -n default 0 default.configured.audio.sink '{"name":"hrtf.sink"}' Spa:String:JSON >/dev/null 2>&1; sleep 1
echo "probe like winepulse, hrtf.sink is the DEFAULT sink (tray Enable), no PULSE_SINK: default = $(pactl get-default-sink)"; probe HLG_X=1
pw-metadata -n default 0 default.configured.audio.sink '{"name":"hlg.null"}' Spa:String:JSON >/dev/null 2>&1; sleep 1

echo "-- stereo stream: must be the STEREO node's upmix render"
render stereo "$W/st.wav" "$W/ref_stereo_upmix.wav"
run st-pw "$W/ref_stereo_upmix.wav" pw-cat --playback --target hrtf.sink "$W/st.wav"
echo "    detected after: $(det)"
run st-pulse "$W/ref_stereo_upmix.wav" pa "$W/st.raw" 2 front-left,front-right --device=hrtf.sink
echo "    $(key detected,auto_transitions)"

echo "-- 5.1 stream (RL RR), per-channel bursts: offline auto render and the fixed 5.1 render"
render auto "$W/ch6.wav" "$W/ref_auto6.wav"; grep -h 'detected:\|transitions:' "$OUT/render.log" | tail -4 | sed 's/^/    offline /'
run a6 "$W/ref_auto6.wav" pa "$W/ch6.raw" 6 $MAP6 --device=hrtf.sink
echo "    right after: $(key detected,auto_transitions)"
echo "   5.1 with SL SR labels:"; run a6side "$W/ref_auto6.wav" pa "$W/ch6.raw" 6 front-left,front-right,front-center,lfe,side-left,side-right --device=hrtf.sink
echo "    stream gone -> $(wait_det stereo && echo "detected stereo again (no-stream hint)" || echo "STILL $(det)")"

echo "-- 7.1 stream"
render auto "$W/ch8.wav" "$W/ref_auto8.wav"; grep -h 'detected:\|transitions:' "$OUT/render.log" | tail -5 | sed 's/^/    offline /'
run a8 "$W/ref_auto8.wav" pa "$W/ch8.raw" 8 $MAP8 --device=hrtf.sink
echo "    $(key detected,auto_transitions)"
echo "    stream gone -> $(wait_det stereo && echo "detected stereo again" || echo "STILL $(det)")"
echo "-- 7.1 noise on all channels from the start: the fixed 7.1 render"
head -c $((48000*4*8*4)) "$W/noise8.raw" >"$W/n8.raw"; python3 - "$W" <<'PYEOF'
import sys, numpy as np, os
sys.path.insert(0, os.environ["REPO_TOOLS"]); from m2_compare import write_wav
w = sys.argv[1]
for ch in (2, 6, 8):
    x = np.fromfile(f"{w}/noise{ch}.raw", "<f4").reshape(-1, ch)[:48000 * 4]; write_wav(f"{w}/n{ch}.wav", x, 48000); x.tofile(f"{w}/n{ch}.raw")
PYEOF
render 7.1 "$W/n8.wav" "$W/ref_n8.wav"; render 5.1 "$W/n6.wav" "$W/ref_n6.wav"; render stereo "$W/n2.wav" "$W/ref_n2.wav"
run n8 "$W/ref_n8.wav" pa "$W/n8.raw" 8 $MAP8 --device=hrtf.sink; wait_det stereo
run n6 "$W/ref_n6.wav" pa "$W/n6.raw" 6 $MAP6 --device=hrtf.sink; wait_det stereo
run n2 "$W/ref_n2.wav" pa "$W/n2.raw" 2 front-left,front-right --device=hrtf.sink

echo "-- mixture: a stereo app (20 s) + a 5.1 stream (per-channel bursts) into the same sink"
t0=$(st | python3 -c 'import json,sys; print(json.load(sys.stdin)["auto_transitions"])')
pa "$W/noise2.raw" 2 front-left,front-right --device=hrtf.sink >/dev/null 2>&1 & P=$!; PIDS+=($P); sleep 2
echo "    stereo app alone: $(det)"
pa "$W/ch6.raw" 6 $MAP6 --device=hrtf.sink >/dev/null 2>&1; echo "    after the 5.1 stream ended (stereo app still playing): $(det)"
sleep 6; echo "    6 s later: $(det)"; wait $P
t1=$(st | python3 -c 'import json,sys; print(json.load(sys.stdin)["auto_transitions"])')
echo "    mode changes during the mixture: $((t1-t0)) (1 = promoted once, never flapped)"
echo "    all streams gone -> $(wait_det stereo && echo "detected stereo again" || echo "STILL $(det)")"
grep -h 'auto layout' "$OUT/node-auto.log" | sed 's/^/    log: /' | tail -12
kill -TERM $NODE; wait $NODE 2>/dev/null; sleep 0.5

echo "-- control: the same 7.1 noise through a FIXED layout = 7.1 node (harness residual of a stream that starts mid-quantum)"
cfg 7.1
"$BIN/hrtf-pw" --config "$XDG_CONFIG_HOME/hrtf-linux/hrtf.toml" --target hlg.null >"$OUT/node-fixed71.log" 2>&1 & NODE=$!; PIDS+=($NODE)
for _ in $(seq 60); do st | grep -q '"state":"running"' && break; sleep 0.2; done; sleep 1
run n8-fixed "$W/ref_n8.wav" pa "$W/n8.raw" 8 $MAP8 --device=hrtf.sink
kill -TERM $NODE; wait $NODE 2>/dev/null; sleep 0.5

echo; echo "================ CPU / xruns (20 s continuous noise) ================"
for L in stereo auto:2 auto:6 auto:8 7.1; do
    N=${L#auto:}; LAY=${L%%:*}
    case $L in stereo) N=2 ;; 7.1) N=8 ;; esac
    case $N in 2) MAP=front-left,front-right ;; 6) MAP=$MAP6 ;; 8) MAP=$MAP8 ;; esac
    cfg $LAY
    "$BIN/hrtf-pw" --config "$XDG_CONFIG_HOME/hrtf-linux/hrtf.toml" --target hlg.null >"$OUT/node-cpu-$L.log" 2>&1 & NODE=$!; PIDS+=($NODE)
    for _ in $(seq 60); do st | grep -q '"state":"running"' && break; sleep 0.2; done
    pa "$W/noise$N.raw" $N $MAP --device=hrtf.sink >/dev/null 2>&1 & P=$!; PIDS+=($P); sleep 3
    t0=$(awk '{print $14+$15}' /proc/$NODE/stat); s0=$(date +%s.%N); sleep 18; t1=$(awk '{print $14+$15}' /proc/$NODE/stat); s1=$(date +%s.%N)
    j=$(st); echo "layout $LAY, $N ch noise: process CPU $(python3 -c "print(f'{($t1-$t0)/$(getconf CLK_TCK)/($s1-$s0)*100:.2f} % of one core')")  $(echo "$j" | python3 -c 'import json,sys; d=json.load(sys.stdin); print({k:d.get(k) for k in ("detected","quantum","dsp_load_avg_pct","dsp_max_us","no_input","no_output","oversize","transitional")})')  RSS $(awk '/VmRSS/{print $2" kB"}' /proc/$NODE/status)"
    wait $P; kill -TERM $NODE; wait $NODE 2>/dev/null; sleep 0.5
done

echo; echo "================ hrtfctl run with [node] layout = auto ================"
printf '#!/bin/bash\necho "PULSE_SINK=$PULSE_SINK"; pactl list sinks | grep -A8 "Name: hrtf.sink$" | grep "Sample Spec\\|Channel Map" | tr -d "\\t"\nhead -c 38400 /dev/zero | timeout 5 pacat -v --fix-channels --raw --format=float32le --rate=48000 --channels=2 2>&1 | grep -i "using sample\\|device"\n"$HRTFCTL" status 2>/dev/null | grep "^layout\\|^detected"\n' >"$ISO/bin/fakeprobe"; chmod +x "$ISO/bin/fakeprobe"
cfg auto; HRTFCTL="$BIN/hrtfctl" "$BIN/hrtfctl" run -- fakeprobe 2>"$OUT/run-auto.log" | sed 's/^/    /'; sleep 7
