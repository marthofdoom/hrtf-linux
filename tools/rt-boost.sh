#!/usr/bin/env bash
# Ask rtkit (no sudo, no relog) to give your PipeWire data-loop threads realtime scheduling (SCHED_RR 20 = rtkit's max).
# Temporary: lasts until PipeWire restarts. Permanent fix: add your user to the `pipewire` group and re-login (see docs/USING.md).
# Undo: `systemctl --user restart pipewire pipewire-pulse wireplumber` (or re-login).
# usage: tools/rt-boost.sh [priority]   (default 20, rtkit refuses more than its MaxRealtimePriority)
set -euo pipefail
prio="${1:-20}"
for pid in $(pgrep -u "$(id -u)" -x -f 'pipewire|/usr/bin/pipewire|pipewire-pulse|/usr/bin/pipewire-pulse' | sort -u); do
  for tid in $(ps -L -p "$pid" -o tid=,comm= | awk '$2 ~ /^data-loop/ {print $1}'); do
    if busctl --system call org.freedesktop.RealtimeKit1 /org/freedesktop/RealtimeKit1 \
        org.freedesktop.RealtimeKit1 MakeThreadRealtimeWithPID ttu "$pid" "$tid" "$prio" >/dev/null 2>&1; then
      echo "pid $pid tid $tid -> realtime $prio"
    else
      echo "pid $pid tid $tid: rtkit refused" >&2
    fi
  done
done
ps -eLo pid,tid,cls,rtprio,comm | awk '$5 ~ /data-loop/' 
