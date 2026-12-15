#!/usr/bin/env python3
"""Record what a game sends to PipeWire, before any HRTF processing.

Taps the output ports of every playback stream (all channels, as the game made
them) with an extra pw-record. Existing links are left alone; nothing is
reconfigured. Ctrl+C ends early.

    python3 tools/capture_game.py [seconds] [--delay S] [--match TEXT]
"""
import argparse
import json
import os
import signal
import subprocess
import sys
import time


def dump():
    return json.loads(subprocess.check_output(["pw-dump", "--no-colors"]))


def props(obj):
    return (obj.get("info") or {}).get("props") or {}


def playback_streams(objs, match):
    """[(node_id, label, [(port_id, channel)])] for every output stream."""
    out = []
    for o in objs:
        p = props(o)
        if not o["type"].endswith(":Node") or p.get("media.class") != "Stream/Output/Audio":
            continue
        name = p.get("node.name", "")
        if name.startswith(("hrtf", "output.hrtf")) or p.get("application.name") == "hrtf-pw":
            continue
        label = f"{p.get('application.name', '?')} / {name}"
        if match and match.lower() not in label.lower():
            continue
        ports = []
        for q in objs:
            pp = props(q)
            if (q["type"].endswith(":Port") and pp.get("node.id") == o["id"]
                    and q["info"].get("direction") == "output"
                    and str(pp.get("port.monitor", "false")) != "true"):
                ports.append((pp.get("port.id", 0), q["id"], pp.get("audio.channel", "UNK")))
        if ports:
            out.append((o["id"], label, [(i, ch) for _, i, ch in sorted(ports)]))
    return out


def input_ports(node_name):
    for _ in range(50):
        objs = dump()
        ids = [o["id"] for o in objs
               if o["type"].endswith(":Node") and props(o).get("node.name") == node_name]
        if ids:
            ports = sorted((props(o).get("port.id", 0), o["id"]) for o in objs
                           if o["type"].endswith(":Port") and props(o).get("node.id") == ids[0]
                           and o["info"].get("direction") == "input")
            if ports:
                return [i for _, i in ports]
        time.sleep(0.1)
    return []


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("seconds", nargs="?", type=float, default=30)
    ap.add_argument("--delay", type=float, default=5, help="countdown before recording")
    ap.add_argument("--match", default="", help="only streams whose name contains TEXT")
    ap.add_argument("--out", default=os.path.expanduser("~/.local/state/hrtf-linux/capture"))
    a = ap.parse_args()

    print(f"Recording {a.seconds:.0f} s, starting in {a.delay:.0f} s. Switch to the game now.")
    time.sleep(a.delay)

    streams = playback_streams(dump(), a.match)
    if not streams:
        sys.exit("No playback stream found. Is the game running and making sound?")

    os.makedirs(a.out, exist_ok=True)
    stamp = time.strftime("%Y%m%d-%H%M%S")
    procs = []
    try:
        for node, label, ports in streams:
            chans = [c for _, c in ports]
            rec = f"hrtf-capture-{node}"
            path = os.path.join(a.out, f"{stamp}-{node}-{'_'.join(chans)}.wav")
            cmd = ["pw-record", "--format", "f32", "--rate", "48000",
                   "--channels", str(len(ports)), "-P",
                   json.dumps({"node.name": rec, "node.autoconnect": False})]
            if "UNK" not in chans:
                cmd += ["--channel-map", ",".join(chans)]
            procs.append(subprocess.Popen(cmd + [path]))
            dst = input_ports(rec)
            if len(dst) != len(ports):
                print(f"  could not set up recorder for {label}", file=sys.stderr)
                continue
            for (src, _), d in zip(ports, dst):
                subprocess.run(["pw-link", str(src), str(d)], check=False)
            print(f"  {label}: {len(ports)} ch ({' '.join(chans)}) -> {path}")
        time.sleep(a.seconds)
    except KeyboardInterrupt:
        pass
    finally:
        for p in procs:
            p.send_signal(signal.SIGINT)
        for p in procs:
            try:
                p.wait(timeout=5)
            except subprocess.TimeoutExpired:
                p.kill()
    print("Done.")


if __name__ == "__main__":
    main()
