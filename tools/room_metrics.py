#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""room_metrics.py - objective numbers for the optional room model (D-110..D-114).

usage: room_metrics.py MANIFEST_DIR --render ROOM=DIR [ROOM=DIR ...] --ids ID[,ID...] [--md OUT.md]
  MANIFEST_DIR  location signal set (tools/make_game_stereo_signals.py output: manifest + dry sources)
  ROOM=DIR      renders of the items (DIR/<id>.wav) with that room setting; the first is the reference (off)

Per item and room setting:
  level   total two-ear output power re the reference, dB
  spec    1/3-octave (125 Hz-16 kHz) two-ear power re reference: max |dB| and the values at 500/2k/8k
  IACC    output interaural cross-correlation max (|lag| <= 1 ms), broadband 300 Hz-16 kHz and per octave
  --impulse HRTFCTL  exact DRR / early-late from impulse renders (pan cp_lin az 0/30/60/90, upmix
          mode relocate, LF split off so the whole output is the HRTF branch): room part R = on - g_d off
          exactly (g_d from the render log), both pink-weighted (D-016 reference); DRR = P(g_d off) / P(R); early/late = R energy 0-50 / 50-250 ms.
          (A Welch-identified DRR on noise items is dominated by the 191 ms DF-EQ tail and estimation noise.)
Externalisation itself cannot be measured with these numbers (no validated objective model): they
only show that the room adds the intended amount of reflected energy and decorrelation.
"""
import argparse
import json
import os
import sys

import numpy as np
import scipy.io.wavfile as wavfile
import scipy.signal as sig

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import location_eval as le  # noqa: E402


def iacc(l, r, fs, band=None):
    if band is not None:
        sos = sig.butter(4, band, "bandpass", fs=fs, output="sos")
        l, r = sig.sosfiltfilt(sos, l), sig.sosfiltfilt(sos, r)
    n = 1 << int(np.ceil(np.log2(len(l) * 2)))
    L, R = np.fft.rfft(l, n), np.fft.rfft(r, n)
    c = np.fft.irfft(L * np.conj(R), n)
    m = int(1e-3 * fs)
    c = np.concatenate([c[-m:], c[: m + 1]])
    return float(np.max(np.abs(c)) / np.sqrt(np.sum(l * l) * np.sum(r * r) + 1e-300))


def third_oct(y, fs):
    f, p = sig.welch(y, fs, "hann", 8192, axis=0)
    p = p.sum(axis=1)
    cs = 1000.0 * 2.0 ** (np.arange(-9, 13) / 3.0)  # 125 Hz .. 16 kHz
    out = []
    for c in cs:
        m = (f >= c * 2 ** (-1 / 6)) & (f < c * 2 ** (1 / 6))
        out.append(p[m].sum())
    return cs, np.array(out)


def pinkw(y, fs):
    """Pink weighting (|W|^2 ~ 1/f, 20 Hz-20 kHz), so impulse energies read as for pink input (the
    D-016 / D-111 reference); a white impulse would overstate the DRR (damping removes more of white)."""
    n = len(y)
    f = np.fft.rfftfreq(n, 1 / fs)
    w = np.where((f >= 20) & (f <= 20000), 1 / np.sqrt(np.maximum(f, 1)), 0.0)
    return np.fft.irfft(np.fft.rfft(y, axis=0) * w[:, None], n, axis=0)


def impulse_rows(ctl, rooms, fs=48000):
    import re
    import subprocess
    import tempfile
    rows = []
    with tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR")) as td:
        for az in (0, 30, 60, 90):
            phi = np.pi / 4 * (1 - az / 90)
            x = np.zeros((fs, 2), np.float32)
            x[100] = [np.cos(phi), np.sin(phi)]
            wavfile.write(f"{td}/in.wav", fs, x)
            out = {}
            for r in ["off"] + rooms:
                p = subprocess.run([ctl, "render", "--layout", "stereo", "--upmix-mode", "relocate",
                                    "--lf-crossover-hz", "0", "--room", r, f"{td}/in.wav", f"{td}/{r}.wav"],
                                   capture_output=True, text=True, check=True)
                m = re.search(r"direct ([+-][0-9.]+) dB", p.stderr)
                out[r] = (wavfile.read(f"{td}/{r}.wav")[1].astype(np.float64), float(m.group(1)) if m else 0.0)
            off = out["off"][0]
            for r in rooms:
                y, gdb = out[r]
                g = 10 ** (gdb / 20)
                n = min(len(y), len(off))
                R = pinkw(y[:n] - g * off[:n], fs)
                D = pinkw(g * off[:n], fs)
                e = np.sum(R ** 2, axis=1)
                t50, t250 = 100 + int(0.05 * fs), 100 + int(0.25 * fs)
                drr_ = 10 * np.log10(np.sum(D ** 2) / np.sum(R ** 2))
                el_ = 10 * np.log10(e[:t50].sum() / max(e[t50:t250].sum(), 1e-30))
                lr = 10 * np.log10(np.sum(R[:, 0] ** 2) / np.sum(R[:, 1] ** 2))
                rows.append(f"| {az} | {r} | {gdb:+.2f} | {drr_:+.1f} | {el_:+.1f} | {lr:+.1f} |")
    return rows


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("manifest_dir")
    ap.add_argument("--render", nargs="+", required=True)
    ap.add_argument("--ids", required=True)
    ap.add_argument("--md", default=None)
    ap.add_argument("--json", default=None)
    ap.add_argument("--impulse", default=None, help="hrtfctl binary for the exact impulse DRR table")
    a = ap.parse_args()
    man = json.load(open(os.path.join(a.manifest_dir, "manifest.json")))
    items = {i["id"]: i for i in man["items"]}
    rooms = [r.split("=", 1) for r in a.render]
    octs = [500, 1000, 2000, 4000, 8000]
    rows, js = [], []
    for iid in a.ids.split(","):
        it = items[iid]
        src = next(s for s in it["sources"] if s["role"] == "target")
        fs, x = wavfile.read(os.path.join(a.manifest_dir, src["dry"]))
        x = x.astype(np.float64)
        ref = None
        for name, d in rooms:
            fs2, Y = wavfile.read(os.path.join(d, f"{iid}.wav"))
            assert fs2 == fs
            Y = Y.astype(np.float64)[: len(x) + int(0.3 * fs)]
            p = float(np.sum(Y ** 2))
            cs, toct = third_oct(Y, fs)
            Yc = Y[: len(x)] if len(Y) >= len(x) else np.pad(Y, ((0, len(x) - len(Y)), (0, 0)))
            r = dict(item=iid, room=name, power=p, toct=toct,
                     iacc_bb=iacc(Y[:, 0], Y[:, 1], fs, (300, 16000)),
                     iacc_oct=[iacc(Y[:, 0], Y[:, 1], fs, (o / np.sqrt(2), min(o * np.sqrt(2), 0.45 * fs))) for o in octs],
                     )
            if ref is None:
                ref = r
            r["level"] = 10 * np.log10(p / ref["power"])
            sd = 10 * np.log10(np.maximum(toct, 1e-30) / np.maximum(ref["toct"], 1e-30))
            r["spec_max"] = float(np.max(np.abs(sd)))
            r["spec"] = {int(c): float(v) for c, v in zip(cs, sd) if int(round(c)) in (500, 2000, 8000) or abs(c - 2000) < 1 or abs(c - 7999) < 2}
            rows.append(r)
            js.append({k: (v.tolist() if isinstance(v, np.ndarray) else v) for k, v in r.items()})
    hdr = ("| item | room | level dB | 1/3-oct max dB | @500/2k/8k dB | IACC bb | IACC 500/1k/2k/4k/8k | "
           "\n|---|---|---|---|---|---|---|")
    lines = [hdr]
    for r in rows:
        sp = "/".join(f"{v:+.2f}" for v in r["spec"].values())
        lines.append(f"| {r['item']} | {r['room']} | {r['level']:+.2f} | {r['spec_max']:.2f} | {sp} | {r['iacc_bb']:.3f} | "
                     + "/".join(f"{v:.2f}" for v in r["iacc_oct"]) + " |")
    if a.impulse:
        lines += ["", "| impulse pan cp_lin az | room | direct gain dB | DRR dB | early/late dB | room ear L/R level dB |",
                  "|---|---|---|---|---|---|"]
        lines += impulse_rows(a.impulse, [r for r, _ in rooms if r != "off"])
    txt = "\n".join(lines)
    print(txt)
    if a.md:
        open(a.md, "w").write(txt + "\n")
    if a.json:
        json.dump(js, open(a.json, "w"), indent=1)


if __name__ == "__main__":
    main()
