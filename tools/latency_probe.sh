#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Read-only latency report of the RUNNING PipeWire session: clock settings, sinks and playback
# streams (node.latency, pulse buffer attrs, ALSA period/headroom), pw-top QUANT/RATE/ERR, the live
# ALSA `delay` of running playback devices (sampled), the hrtf node's own numbers, and a summary.
# Touches nothing: only pw-metadata (read), pw-dump, pw-top, /proc/asound reads and `hrtfctl status`.
# usage: tools/latency_probe.sh [--samples N]     (N = ALSA delay samples, ~4 ms apart; default 200)
# Every line is tagged [measured] (read from the live system now), [derived] (computed from
# measured values) or [fixed] (a constant measured earlier, not re-measured here).
set -u
samples=200
while [ $# -gt 0 ]; do
  case "$1" in
    --samples) samples="${2:-}"; shift 2 || { echo "--samples needs a value" >&2; exit 2; } ;;
    --samples=*) samples="${1#*=}"; shift ;;
    -h|--help) sed -n '2,9p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1 (see --help)" >&2; exit 2 ;;
  esac
done
case "$samples" in ''|*[!0-9]*) echo "--samples needs a positive integer" >&2; exit 2 ;; esac
[ "$samples" -ge 1 ] || { echo "--samples needs a positive integer" >&2; exit 2; }
command -v python3 >/dev/null 2>&1 || { echo "python3 not found" >&2; exit 1; }

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
hrtfctl_bin=""
if command -v hrtfctl >/dev/null 2>&1; then
  hrtfctl_bin="$(command -v hrtfctl)"
elif [ -x "$here/../target/release/hrtfctl" ]; then
  hrtfctl_bin="$here/../target/release/hrtfctl"
fi

echo "== clock settings (pw-metadata -n settings 0) [measured]"
if command -v pw-metadata >/dev/null 2>&1; then
  pw-metadata -n settings 0 2>&1 | grep -E 'clock\.' || echo "  (no clock.* keys)"
else
  echo "  pw-metadata not found"
fi

HRTFCTL="$hrtfctl_bin" SAMPLES="$samples" exec python3 - <<'PY'
import json, os, re, subprocess, sys, time, glob

def run(cmd, timeout=15):
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
        return r.returncode, r.stdout, r.stderr
    except Exception as e:  # missing tool, timeout
        return 127, "", str(e)

def pct(v, q):
    s = sorted(v)
    return s[min(len(s) - 1, int(round(q * (len(s) - 1))))]

summary = {}   # label -> (value string, tag)
nodes = []
print("\n== nodes (pw-dump) [measured]")
rc, out, err = run(["pw-dump"])
if rc != 0:
    print("  pw-dump failed:", err.strip()[:200])
else:
    try:
        dump = json.loads(out)
    except Exception as e:
        dump = []
        print("  pw-dump output not parseable:", e)
    for o in dump:
        p = (o.get("info") or {}).get("props") or {}
        mc = p.get("media.class")
        if mc not in ("Audio/Sink", "Stream/Output/Audio"):
            continue
        nodes.append(p)
        ch = p.get("audio.channels")
        try:
            ch = int(ch) if ch is not None else None
        except ValueError:
            ch = None
        print(f"  [{mc}] node.name={p.get('node.name')} application.name={p.get('application.name')}"
              f" node.latency={p.get('node.latency')}")
        for key in ("pulse.attr.tlength", "pulse.attr.minreq"):
            if key in p:
                try:
                    b = int(p[key])
                except ValueError:
                    continue
                # frame size: 4 bytes per sample (f32/s32 assumption) x channels; format is not in the dump
                fmt = p.get("audio.format")
                bps = {"S16LE": 2, "S16": 2, "S24LE": 3, "S32LE": 4, "S32": 4, "F32LE": 4, "F32": 4}.get(fmt)
                approx = ""
                if bps is None:
                    bps = 4
                    approx = " approx"
                if ch:
                    fs = bps * ch
                    rate = 48000
                    fr = b / fs
                    print(f"      {key}={b} bytes = {fr:.0f} frames = {fr * 1000 / rate:.1f} ms"
                          f" ({ch} ch x {bps} B, 48 kHz assumed){approx} [derived]")
                    if key == "pulse.attr.tlength":
                        ms = fr * 1000 / rate
                        cur = summary.get("pulse")
                        if cur is None or ms > cur[2]:
                            summary["pulse"] = (f"{ms:.1f} ms ({p.get('application.name') or p.get('node.name')})"
                                                f"{approx}", "derived", ms)
                else:
                    print(f"      {key}={b} bytes (channels unknown, not converted)")
        for key in ("api.alsa.period-size", "api.alsa.headroom", "api.alsa.pcm.card", "api.alsa.path"):
            if key in p:
                print(f"      {key}={p[key]}")

print("\n== pw-top (last of 2 iterations; nodes in state R) [measured]")
rc, out, err = run(["pw-top", "-b", "-n", "2"], timeout=20)
if rc != 0:
    print("  pw-top failed:", err.strip()[:200])
else:
    lines = out.splitlines()
    starts = [i for i, l in enumerate(lines) if l.startswith("S ") or l.startswith("S\t")]
    block = lines[starts[-1]:] if starts else lines
    if block:
        print("  " + block[0])
    quants = []
    for l in block[1:]:
        f = l.split()
        if f and f[0] == "R":
            print("  " + l)
            # S ID QUANT RATE WAIT BUSY W/Q B/Q ERR FORMAT NAME
            if len(f) > 3 and f[2].isdigit() and f[3].isdigit():
                quants.append((int(f[2]), int(f[3])))

print("\n== ALSA playback devices in state RUNNING [measured]")
cards = set()
for p in nodes:
    if p.get("media.class") == "Audio/Sink" and p.get("api.alsa.pcm.card") not in (None, ""):
        cards.add(str(p["api.alsa.pcm.card"]))
paths = []
for c in sorted(cards) or [re.search(r"card(\d+)", x).group(1) for x in glob.glob("/proc/asound/card[0-9]*")]:
    paths += sorted(glob.glob(f"/proc/asound/card{c}/pcm*p/sub0"))
n = int(os.environ["SAMPLES"])
found = False
best_p50_ms = None
for d in paths:
    try:
        st = open(d + "/status").read()
    except OSError:
        continue
    if not re.search(r"^state:\s*RUNNING", st, re.M):
        continue
    found = True
    hw = {}
    try:
        for l in open(d + "/hw_params"):
            if ":" in l:
                k, v = l.split(":", 1)
                hw[k.strip()] = v.strip()
    except OSError:
        pass
    try:
        rate = int(hw.get("rate", "").split()[0])
    except (ValueError, IndexError):
        rate = 48000
    print(f"  {d}: rate={hw.get('rate')} period_size={hw.get('period_size')} buffer_size={hw.get('buffer_size')}")
    ds = []
    for _ in range(n):
        try:
            m = re.search(r"^delay\s*:\s*(-?\d+)", open(d + "/status").read(), re.M)
        except OSError:
            break
        if m:
            ds.append(int(m.group(1)))
        time.sleep(0.004)
    if ds:
        mn, md, mx = min(ds), pct(ds, 0.5), max(ds)
        print(f"    delay over {len(ds)} samples: min {mn} / p50 {md} / max {mx} frames"
              f" = {mn * 1000 / rate:.2f} / {md * 1000 / rate:.2f} / {mx * 1000 / rate:.2f} ms")
        ms = md * 1000 / rate
        if best_p50_ms is None or ms > best_p50_ms:
            best_p50_ms = ms
if not found:
    print("  none running (or card not found)")
if best_p50_ms is not None:
    summary["device"] = (f"{best_p50_ms:.2f} ms", "measured", best_p50_ms)

print("\n== hrtf node (hrtfctl status) [measured]")
hb = os.environ.get("HRTFCTL")
node_ms = None
if not hb:
    print("  hrtfctl not found")
else:
    rc, out, err = run([hb, "status"])
    kv = {}
    for l in out.splitlines():
        if ":" in l:
            k, v = l.split(":", 1)
            kv[k.strip()] = v.strip()
    if kv.get("node_reachable") != "true":
        print("  node not running / not reachable (skipped)")
    else:
        for k in ("node_quantum", "node_adapter_latency_samples", "node_latency_ms"):
            print(f"  {k}: {kv.get(k, '(absent)')}")
        try:
            node_ms = float(kv["node_latency_ms"])
            summary["node"] = (f"{node_ms:.2f} ms ({kv.get('node_adapter_latency_samples')} samples)", "measured", node_ms)
        except (KeyError, ValueError):
            pass

# graph quantum: from pw-top R nodes (largest) -> ms
q_ms = None
try:
    if quants:
        qn, qr = max(quants, key=lambda t: t[0] / t[1])
        q_ms = qn * 1000 / qr
        summary["quantum"] = (f"{qn}/{qr} = {q_ms:.2f} ms (largest among running nodes)", "measured", q_ms)
except NameError:
    pass

print("\n== summary (m = measured now, d = derived from measured, f = fixed constant)")
def line(label, key, tagchar):
    if key in summary:
        v, tag, _ = summary[key]
        print(f"  [{tag[0]}] {label}: {v}")
    else:
        print(f"  [-] {label}: n/a")
line("pulse stream buffer (tlength, upper bound)", "pulse", "d")
line("graph quantum", "quantum", "m")
line("hrtf node adapter", "node", "m")
print("  [f] HRIR onset: 0.27 ms (fixed, measured earlier; not re-measured here)")
line("device buffer p50", "device", "m")
parts = [summary[k][2] for k in ("quantum", "node", "device") if k in summary] + [0.27]
tot = sum(parts)
missing = [k for k in ("quantum", "node", "device") if k not in summary]
extra = f"; missing: {', '.join(missing)}" if missing else ""
print(f"  [d] audio path after the game's own mixer (approx): {tot:.2f} ms"
      f" = quantum + hrtf adapter + 0.27 + device p50, excluding the pulse stream buffer{extra}")
print("      (add up to the pulse tlength above for a worst-case figure including a Pulse client's own buffering)")
PY
