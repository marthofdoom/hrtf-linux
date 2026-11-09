#!/bin/bash
# SPDX-License-Identifier: MIT
# e2e_fakegame.sh - first-use end-to-end test: INSTALLED binaries, used as Steam would use them
# (`hrtfctl run -- <fake game>`), in an ISOLATED PipeWire + WirePlumber + pipewire-pulse instance.
#
# usage: tools/e2e_fakegame.sh [OUTDIR]        (default evidence/e2e-fakegame; needs `cargo build --release` done)
# env:   HLG_DIR  isolated runtime root (default /tmp/hlg; socket paths must stay < 108 bytes; must not exist)
#
# Safety: never touches the real PipeWire/WirePlumber/default sink/systemd/~/.config. Everything runs with its own
# XDG_RUNTIME_DIR/HOME; systemd-run and systemctl are STUBS (so the real systemd-run start path is NOT exercised);
# only PIDs started here are signalled (never pkill by name); the tree is deleted at exit.
# Not reproducible here: real systemd-run (cgroup/unit), pressure-vessel, a real Proton game, RT scheduling, real audio hw.
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${1:-$ROOT/evidence/e2e-fakegame}
ISO=${HLG_DIR:-/tmp/hlg}
[ -e "$ISO" ] && { echo "$ISO exists; remove it (or set HLG_DIR) and retry" >&2; exit 2; }
for b in hrtfctl hrtf-pw; do [ -x "$ROOT/target/release/$b" ] || { echo "build first: cargo build --release -p hrtf-pw -p hrtf-cli" >&2; exit 2; }; done
for b in pipewire wireplumber pipewire-pulse pw-cat pw-record pw-link pw-cli pw-metadata paplay setsid python3; do
    command -v $b >/dev/null || { echo "missing tool: $b" >&2; exit 2; }
done
mkdir -p "$OUT" && OUT=$(cd "$OUT" && pwd)
mkdir -m 700 -p "$ISO" "$ISO/run" "$ISO/home" "$ISO/bin" "$ISO/work"

# ---- isolated environment (nothing of the real session leaks in)
export PYTHONUSERBASE=${PYTHONUSERBASE:-$(python3 -m site --user-base)} # numpy lives in the user site; HOME is redirected below
export HLG_ISO=$ISO
export XDG_RUNTIME_DIR=$ISO/run PIPEWIRE_RUNTIME_DIR=$ISO/run PULSE_RUNTIME_PATH=$ISO/run/pulse
export HOME=$ISO/home XDG_CONFIG_HOME=$ISO/home/.config XDG_STATE_HOME=$ISO/home/.state XDG_DATA_HOME=$ISO/home/.local/share
export XDG_CACHE_HOME=$ISO/home/.cache DBUS_SESSION_BUS_ADDRESS=disabled:
unset PIPEWIRE_NODE PULSE_SINK PULSE_SERVER PIPEWIRE_REMOTE PIPEWIRE_CONFIG_DIR HRTF_LINUX_DATA HRTF_LINUX_OFF WAYLAND_DISPLAY
PFX=$ISO/prefix
CTL=$PFX/bin/hrtfctl
PIDS=()
cleanup() {
    for p in "${PIDS[@]}"; do kill -INT "$p" 2>/dev/null; done
    sleep 0.3
    if [ -f "$ISO/nodes.pids" ]; then # nodes started by the systemd-run stub: only if still our hrtf-pw
        while read -r p; do
            if [ -r "/proc/$p/cmdline" ] && tr '\0' ' ' <"/proc/$p/cmdline" | grep -q "$PFX/bin/hrtf-pw"; then kill "$p" 2>/dev/null; fi
        done <"$ISO/nodes.pids"
    fi
    for p in "${PIDS[@]}"; do kill "$p" 2>/dev/null; done
    sleep 0.5
    for p in "${PIDS[@]}"; do kill -9 "$p" 2>/dev/null; done
    case $ISO in /tmp/*) rm -rf "$ISO" ;; esac
}
trap cleanup EXIT
trap 'exit 130' INT TERM

# ---- install (also tests tools/install.sh) into a temp prefix, config in the isolated HOME
"$ROOT/tools/install.sh" --no-build --prefix "$PFX" --config-dir "$XDG_CONFIG_HOME/hrtf-linux" >"$OUT/install.log" 2>&1 || { cat "$OUT/install.log"; exit 2; }
HRIR=$PFX/share/hrtf-linux/hrtf/MIT_KEMAR_normal_pinna.hrir
[ -f "$HRIR" ] || { echo "installed HRIR missing" >&2; exit 2; }

# ---- stubs: systemd-run (detached start, like a transient unit) and systemctl (service inactive)
cat >"$ISO/bin/systemd-run" <<'STUB'
#!/bin/bash
echo "$*" >>"$HLG_ISO/sdrun.log"
envs=()
while [ $# -gt 0 ]; do
    case $1 in --) shift; break ;; -E) envs+=("$2"); shift 2 ;; --unit) shift 2 ;; *) shift ;; esac
done
n=$(($(wc -l <"$HLG_ISO/nodes.pids" 2>/dev/null || echo 0) + 1))
setsid -f env "${envs[@]}" bash -c 'echo $$ >>"$HLG_ISO/nodes.pids"; exec "$@" >>"$HLG_ISO/node-'$n'.log" 2>&1' _ "$@" </dev/null >/dev/null 2>&1
exit 0
STUB
cat >"$ISO/bin/systemctl" <<'STUB'
#!/bin/bash
[ "${2:-}" = is-active ] && { echo inactive; exit 3; }
exit 1
STUB
chmod +x "$ISO/bin/systemd-run" "$ISO/bin/systemctl"
export PATH=$ISO/bin:$PATH # the installed bin dir is deliberately NOT on PATH: hrtfctl must find its sibling hrtf-pw

# ---- isolated PipeWire + WirePlumber (no hardware) + pipewire-pulse, null default sink
mkdir -p "$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d" "$ISO/run/pulse"
cat >"$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d/90-iso.conf" <<'EOF2'
wireplumber.profiles = { main = { hardware.audio = disabled, hardware.bluetooth = disabled, hardware.video-capture = disabled } }
EOF2
pipewire >"$OUT/pipewire.log" 2>&1 & PIDS+=($!)
for _ in $(seq 50); do pw-cli info 0 >/dev/null 2>&1 && break; sleep 0.1; done
pw-cli info 0 >/dev/null 2>&1 || { echo "isolated pipewire did not start (see $OUT/pipewire.log)" >&2; exit 2; }
wireplumber >"$OUT/wireplumber.log" 2>&1 & PIDS+=($!)
pipewire-pulse >"$OUT/pipewire-pulse.log" 2>&1 & PIDS+=($!)
pw-cli create-node adapter '{ factory.name=support.null-audio-sink node.name=hlg.null media.class=Audio/Sink object.linger=true audio.position=[FL,FR] priority.session=3000 priority.driver=3000 monitor.channel-volumes=true }' >/dev/null 2>&1
for _ in $(seq 50); do pw-link -i 2>/dev/null | grep -q '^hlg.null:playback_FL' && break; sleep 0.1; done
pw-metadata -n default 0 default.configured.audio.sink '{"name":"hlg.null"}' Spa:String:JSON >/dev/null 2>&1
sleep 1.5

# ---- helpers
ctl_sock() { python3 -c 'import socket,sys
s=socket.socket(socket.AF_UNIX); s.settimeout(2); s.connect(sys.argv[1]); s.sendall((sys.argv[2]+"\n").encode())
print(s.makefile().readline().strip())' "$XDG_RUNTIME_DIR/hrtf-linux/hrtf.sink.sock" "$1" 2>/dev/null; }
leases() { ctl_sock status | python3 -c 'import json,sys; print(json.load(sys.stdin).get("leases","?"))' 2>/dev/null || echo none; }
node_up() { [ -n "$(ctl_sock ping)" ]; }
wait_up() { for _ in $(seq $((${1:-12} * 5))); do node_up && return 0; sleep 0.2; done; return 1; }
wait_gone() { # prints seconds until the node no longer answers (max $1)
    local t0=$SECONDS
    while node_up; do [ $((SECONDS - t0)) -ge "$1" ] && { echo ">$1"; return 1; }; sleep 0.2; done
    echo $((SECONDS - t0)); return 0
}
start_rec() { pw-record --target hlg.null -P '{ stream.capture.sink=true node.name=hlg.rec }' --format f32 --rate 48000 --channels 2 "$1" >/dev/null 2>&1 & REC=$!; PIDS+=($REC); sleep 0.8; }
stop_rec() { kill -INT "$REC" 2>/dev/null; wait "$REC" 2>/dev/null; }
cond() { local r=$1; shift; [ "$r" = 0 ] && echo PASS || echo FAIL; }
ROWS=()
row() { ROWS+=("$(printf '%-44s %-5s %s' "$1" "$2" "$3")"); }
nodecount() { [ -f "$ISO/nodes.pids" ] && wc -l <"$ISO/nodes.pids" || echo 0; }

# ---- signals + fake games
python3 "$ROOT/tools/make_test_signals.py" "$ISO/work/sig" >/dev/null || exit 2
python3 "$ROOT/tools/m2_compare.py" pad "$ISO/work/sig/clicks_stereo.wav" "$ISO/work/clicks.wav" 1 || exit 2
"$CTL" render --layout stereo --hrir "$HRIR" "$ISO/work/clicks.wav" "$ISO/work/ref.wav" >"$OUT/render.log" 2>&1 || { cat "$OUT/render.log"; exit 2; }
cat >"$ISO/bin/fakegame" <<'GAME'
#!/bin/bash
# fakegame.sh WAV EXITCODE [pw|pulse] [LOOPS]: plays like a game would, on whatever the wrapper's env says.
echo $$ >"$HLG_ISO/game.$$.pid"; echo "PIPEWIRE_NODE=${PIPEWIRE_NODE-} PULSE_SINK=${PULSE_SINK-}" >"$HLG_ISO/game.$$.env"
for _ in $(seq "${4:-1}"); do
    if [ "${3:-pw}" = pulse ]; then paplay "$1"; else pw-cat --playback -P "node.name=fakegame$$" "$1"; fi
done
exit "${2:-0}"
GAME
chmod +x "$ISO/bin/fakegame"
CLICKS=$ISO/work/clicks.wav
linked_to_hrtf() { pw-link -l 2>/dev/null | grep -A3 '^hrtf.sink:playback_FL' | grep -q 'fakegame\|paplay\|pw-cat\|python'; }

# ===== T1: one game, exit code, lease, link, recording vs offline render, node exit after grace
start_rec "$ISO/work/t1.wav"
"$CTL" run -- fakegame "$CLICKS" 7 >"$OUT/t1-run.log" 2>&1 & W=$!; PIDS+=($W)
wait_up 12; r=$?; row "T1 node started by 'hrtfctl run' (installed)" "$(cond $r)" "sibling hrtf-pw via $PFX/bin; stubbed systemd-run"
sleep 1.5
"$CTL" status >"$OUT/t1-status.txt" 2>&1; st=$?
l=$(leases); pw=$(grep -c '^pipewire: connected' "$OUT/t1-status.txt")
[ "$l" = 1 ] && [ "$pw" = 1 ]; row "T1 status during play: leases 1, pipewire connected" "$(cond $?)" "leases=$l (hrtfctl status exit $st: 1 is expected, the unit is not active in run mode)"
linked_to_hrtf; row "T1 game stream linked to hrtf.sink (pw-link -l)" "$(cond $?)" "$(pw-link -l | grep -A1 '^hrtf.sink:playback_FL' | tr '\n' ' ')"
pw-link -l | grep -A1 '^hrtf.sink.output:output_FL\|^hrtf.sink:output_FL' | head -3 >"$OUT/t1-pwlink-out.txt"
wait $W; rc=$?
[ $rc = 7 ]; row "T1 wrapper exit code propagates (7)" "$(cond $?)" "rc=$rc"
g=$(ls "$ISO"/game.*.env | head -1); grep -q 'PIPEWIRE_NODE=hrtf.sink PULSE_SINK=hrtf.sink' "$g"; row "T1 game env PIPEWIRE_NODE/PULSE_SINK set" "$(cond $?)" "$(cat "$g")"
t=$(wait_gone 15); r=$?; [ $r = 0 ] && [ "$t" -ge 3 ] && [ "$t" -le 9 ]; row "T1 node exits ~grace (5 s) after the game" "$(cond $?)" "${t}s after wrapper exit"
stop_rec
res=$(python3 "$ROOT/tools/e2e_compare.py" compare "$ISO/work/t1.wav" "$ISO/work/ref.wav" --min-db -60); r=$?
row "T1 recording == hrtfctl render (null, aligned)" "$(cond $r)" "$res"
cp "$ISO/work/t1.wav" "$ISO/work/ref.wav" "$OUT/" 2>/dev/null
ls "$ISO"/node-1.log >/dev/null 2>&1 && cp "$ISO/node-1.log" "$OUT/t1-node.log"
grep -qi 'error' "$OUT/t1-node.log" 2>/dev/null; row "T1 node log has no ERROR (HRIR from installed share)" "$([ $? = 0 ] && echo FAIL || echo PASS)" "$(grep -i 'hrir' "$OUT/t1-node.log" | head -1 | cut -c1-110)"
rm -f "$ISO"/game.*

# ===== T2: two concurrent games share one node
n0=$(nodecount)
"$CTL" run -- fakegame "$CLICKS" 0 >"$OUT/t2a.log" 2>&1 & WA=$!; PIDS+=($WA)
sleep 2.5
"$CTL" run -- fakegame "$CLICKS" 0 >"$OUT/t2b.log" 2>&1 & WB=$!; PIDS+=($WB)
sleep 1.5
l=$(leases); n1=$(nodecount)
[ "$l" = 2 ] && [ $((n1 - n0)) = 1 ]; row "T2 two games: leases 2, one node process" "$(cond $?)" "leases=$l node processes started=$((n1 - n0))"
wait $WA; ra=$?; wait $WB; rb=$?
[ $ra = 0 ] && [ $rb = 0 ]; row "T2 both wrappers exit 0" "$(cond $?)" "rc=$ra,$rb"
t=$(wait_gone 15); r=$?; [ $r = 0 ] && [ "$t" -ge 3 ] && [ "$t" -le 9 ]; row "T2 node exits ~grace after the LAST game" "$(cond $?)" "${t}s"
rm -f "$ISO"/game.*

# ===== T3: wrapper SIGKILLed mid-play
"$CTL" run -- fakegame "$CLICKS" 0 >"$OUT/t3.log" 2>&1 & W=$!; PIDS+=($W)
wait_up 12; sleep 1.5
GP=$(cat "$ISO"/game.*.pid 2>/dev/null | head -1)
kill -9 $W 2>/dev/null; wait $W 2>/dev/null
sleep 0.5
l=$(leases)
row "T3 after SIGKILL of wrapper, game still plays (info)" "INFO" "leases=$l (1 = game inherited the lease fd, D-061; 0 = none)"
t0=$SECONDS
while [ -n "$GP" ] && kill -0 "$GP" 2>/dev/null && [ $((SECONDS - t0)) -lt 15 ]; do sleep 0.2; done
t=$(wait_gone 15); r=$?; [ $r = 0 ] && [ "$t" -le 9 ]; row "T3 SIGKILLed wrapper: node not stuck, exits after grace" "$(cond $?)" "${t}s after the orphaned game ended"
rm -f "$ISO"/game.*

# ===== T4: node killed mid-play; a normal PULSE client must fall back to the default sink (not silent)
start_rec "$ISO/work/t4.wav"
"$CTL" run -- fakegame "$CLICKS" 0 pulse 4 >"$OUT/t4.log" 2>&1 & W=$!; PIDS+=($W)
wait_up 12; sleep 2
NP=$(tail -1 "$ISO/nodes.pids")
linked_to_hrtf; row "T4 pulse game linked to hrtf.sink before the kill" "$(cond $?)" ""
kill -9 "$NP" 2>/dev/null
sleep 1
pw-link -l >"$OUT/t4-pwlink-after-kill.txt" 2>&1
sleep 3
stop_rec
pk=$(python3 "$ROOT/tools/e2e_compare.py" peak "$ISO/work/t4.wav" --after 4.5)
python3 -c "import sys; sys.exit(0 if float('$pk') > 0.01 else 1)"; row "T4 node killed: pulse game audible on default sink" "$(cond $?)" "peak after kill+3.5 s = $pk (>0.01 required)"
for p in $(cat "$ISO"/game.*.pid 2>/dev/null); do kill "$p" 2>/dev/null; done
wait $W 2>/dev/null
cp "$ISO/work/t4.wav" "$OUT/" 2>/dev/null

echo
echo "================ e2e_fakegame results ($(date +%F\ %T)) ================"
printf '%-44s %-5s %s\n' TEST RESULT DETAIL
printf '%s\n' "${ROWS[@]}"
echo "-----------------------------------------------------------------------"
echo "Not reproducible here: real systemd-run start (stubbed: no cgroup/unit semantics), pressure-vessel fd/env passthrough,"
echo "a real Proton game, RT scheduling (isolated PW is SCHED_OTHER), real hardware output. Logs/recordings: $OUT"
printf '%s\n' "${ROWS[@]}" >"$OUT/results.txt"
if printf '%s\n' "${ROWS[@]}" | grep -q ' FAIL '; then echo "OVERALL: FAIL"; exit 1; fi
echo "OVERALL: PASS"
