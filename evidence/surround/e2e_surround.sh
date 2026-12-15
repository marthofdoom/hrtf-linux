#!/bin/bash
# SPDX-License-Identifier: MIT
# e2e_surround.sh - virtual 5.1/7.1 node end to end in an ISOLATED PipeWire + WirePlumber + pipewire-pulse.
# usage: REPO=... BIN=<dir with hrtfctl,hrtf-pw> HLG_DIR=/tmp/hlg/surr/iso bash e2e_surround.sh OUTDIR
set -u
REPO=${REPO:?} BIN=${BIN:?} OUT=${1:?} ISO=${HLG_DIR:-/tmp/hlg/surr/iso}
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

PY="python3 $T/surr.py"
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

for L in 5.1 7.1; do
    N=6; MAP=$MAP6; NAMES=FL,FR,FC,LFE,RL,RR; [ $L = 7.1 ] && { N=8; MAP=$MAP8; NAMES=$NAMES,SL,SR; }
    echo; echo "================ layout $L ================"
    cfg $L
    "$BIN/hrtf-pw" --config "$XDG_CONFIG_HOME/hrtf-linux/hrtf.toml" --target hlg.null >"$OUT/node-$L.log" 2>&1 & NODE=$!; PIDS+=($NODE)
    for _ in $(seq 60); do st | grep -q '"state":"running"' && break; sleep 0.2; done
    sleep 1
    echo "status: $(st | python3 -c 'import json,sys; d=json.load(sys.stdin); print({k:d[k] for k in ("state","layout","layout_warning","quantum","adapter_latency_samples")})')"
    echo "pactl: $(pactl list sinks | awk '/Name: hrtf.sink$/{f=1} f&&/Sample Specification|Channel Map/{print} f&&/Channel Map/{exit}' | tr -d '\t' | tr '\n' ' ')"
    echo "ports: $(pw-link -i | grep '^hrtf.sink:' | sed 's/.*:playback_//' | tr '\n' ' ')"
    echo "default sink: $(pactl get-default-sink)"
    echo "probe like winepulse (2ch FL,FR request, fix-channels, PULSE_SINK=hrtf.sink, no device):"
    head -c 38400 /dev/zero | PULSE_SINK=hrtf.sink timeout 5 pacat -v --fix-channels --raw --format=float32le --rate=48000 --channels=2 2>&1 | grep -i 'sample spec\|channel map\|device' | sed 's/^/    /'
    render $L "$W/ch$N.wav" "$W/ref$N.wav"
    run pw$N "$W/ref$N.wav" pw-cat --playback --target hrtf.sink --channel-map $( [ $L = 5.1 ] && echo FL,FR,FC,LFE,RL,RR || echo FL,FR,FC,LFE,RL,RR,SL,SR ) "$W/ch$N.wav"
    $PY slots "$W/pw$N.wav" "$W/ref$N.wav" $NAMES
    cp "$W/pw$N.wav" "$OUT/per-channel-$L.wav"
    run pulse-wave$N "$W/ref$N.wav" pa "$W/ch$N.raw" $N $MAP --device=hrtf.sink
    ALSA=front-left,front-right,rear-left,rear-right,front-center,lfe; [ $L = 7.1 ] && ALSA=$ALSA,side-left,side-right
    run pulse-alsaorder$N "$W/ref$N.wav" pa "$W/ch${N}_alsa.raw" $N $ALSA --device=hrtf.sink
    if [ $L = 5.1 ]; then
        run pulse-side51 "$W/ref$N.wav" pa "$W/ch6.raw" 6 front-left,front-right,front-center,lfe,side-left,side-right --device=hrtf.sink
        echo "  -- 7.1 stream into the 5.1 sink (slots FL..SR):"
        run pulse-71into51 "$W/ref$N.wav" pa "$W/ch8.raw" 8 $MAP8 --device=hrtf.sink
        $PY slots "$W/pulse-71into51.wav" "$W/pulse-71into51.wav" FL,FR,FC,LFE,RL,RR,SL,SR | grep recorded
    else
        echo "  -- 5.1 stream into the 7.1 sink (slots FL..RR):"
        run pulse-51into71 "$W/ref$N.wav" pa "$W/ch6.raw" 6 $MAP6 --device=hrtf.sink
        $PY slots "$W/pulse-51into71.wav" "$W/pulse-51into71.wav" FL,FR,FC,LFE,RL,RR | grep recorded
    fi

    echo "  -- stereo stream into the $L sink"
    render $L "$W/st_in$N.wav" "$W/ref_st$N.wav"
    render stereo "$W/st.wav" "$W/ref_stereo_upmix.wav"
    run st-pw$N "$W/ref_st$N.wav" pw-cat --playback --target hrtf.sink "$W/st.wav"
    run st-pulse$N "$W/ref_st$N.wav" pa "$W/st.raw" 2 front-left,front-right --device=hrtf.sink
    echo "  vs the STEREO node's upmix of the same input: $(python3 "$REPO/tools/e2e_compare.py" compare "$W/st-pulse$N.wav" "$W/ref_stereo_upmix.wav")"
    pa "$W/st.raw" 2 front-left,front-right --device=hrtf.sink >/dev/null 2>&1 & P=$!; PIDS+=($P); stream_tap "stereo stream ->"; wait $P
    pa "$W/ch$N.raw" $N $MAP --device=hrtf.sink >/dev/null 2>&1 & P=$!; PIDS+=($P); stream_tap "$N ch stream ->"; wait $P
    pw-cat --playback --target hrtf.sink "$W/st.wav" >/dev/null 2>&1 & P=$!; PIDS+=($P); stream_tap "pw stereo stream ->"; wait $P
    kill -TERM $NODE; wait $NODE 2>/dev/null; sleep 0.5
done

echo; echo "================ CPU / xruns (20 s continuous noise, graph quantum as negotiated) ================"
for L in stereo 5.1 7.1; do
    case $L in stereo) N=2; MAP=front-left,front-right ;; 5.1) N=6; MAP=$MAP6 ;; 7.1) N=8; MAP=$MAP8 ;; esac
    cfg $L
    "$BIN/hrtf-pw" --config "$XDG_CONFIG_HOME/hrtf-linux/hrtf.toml" --target hlg.null >"$OUT/node-cpu-$L.log" 2>&1 & NODE=$!; PIDS+=($NODE)
    for _ in $(seq 60); do st | grep -q '"state":"running"' && break; sleep 0.2; done
    pa "$W/noise$N.raw" $N $MAP --device=hrtf.sink >/dev/null 2>&1 & P=$!; PIDS+=($P); sleep 3
    t0=$(awk '{print $14+$15}' /proc/$NODE/stat); s0=$(date +%s.%N); sleep 18; t1=$(awk '{print $14+$15}' /proc/$NODE/stat); s1=$(date +%s.%N)
    j=$(st); pw-top -b -n 2 >"$OUT/pwtop-$L.txt" 2>/dev/null
    echo "$L: process CPU $(python3 -c "print(f'{($t1-$t0)/$(getconf CLK_TCK)/($s1-$s0)*100:.2f} % of one core')")  $(echo "$j" | python3 -c 'import json,sys; d=json.load(sys.stdin); print({k:d[k] for k in ("quantum","dsp_load_avg_pct","dsp_max_us","cycles","no_input","no_output","oversize","transitional","quantum_changes","adapter_latency_samples")})')  pw-top ERR: $(awk '/hrtf.sink/{e[$NF]=$9} END{for(k in e) printf "%s=%s ", k, e[k]}' "$OUT/pwtop-$L.txt")"
    wait $P; kill -TERM $NODE; wait $NODE 2>/dev/null; sleep 0.5
done

echo; echo "================ hrtfctl run with [node] layout ================"
printf '#!/bin/bash\necho "PULSE_SINK=$PULSE_SINK"; pactl list sinks | grep -A8 "Name: hrtf.sink$" | grep "Sample Spec\\|Channel Map" | tr -d "\\t"\nhead -c 38400 /dev/zero | timeout 5 pacat -v --fix-channels --raw --format=float32le --rate=48000 --channels=2 2>&1 | grep -i "channel map\\|device"\n' >"$ISO/bin/fakeprobe"; chmod +x "$ISO/bin/fakeprobe"
for L in 5.1 7.1; do cfg $L; echo "-- layout $L"; "$BIN/hrtfctl" run -- fakeprobe 2>"$OUT/run-$L.log" | sed 's/^/    /'; sleep 7; done
cp "$OUT/node-5.1.log" "$OUT/node-5.1.txt" 2>/dev/null
