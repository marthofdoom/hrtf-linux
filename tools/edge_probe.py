#!/usr/bin/env python3
"""Block-edge artifact probe (crackle detector) for the adaptive stereo upmix.
Generates a music-like stereo signal (detuned wide pads, centre bass, slowly auto-panned lead, hard-panned percussion, decorrelated noise bed),
renders it with hrtfctl in several configurations and reports edge/inner(d2): second-difference energy at block boundaries divided by
the energy elsewhere. 1.00 = clean (original, passthrough, fixed +-30 pair). A value well above 1 = a step at every block boundary
(B=128 -> 375 Hz crackle/buzz). Measured 2026-11-04 (before the fix): auto/relocate 2.65-3.04, upmix off 0.99.
Usage: python3 tools/edge_probe.py [--hrtfctl PATH] [--blocks 64,128,256] [--max-ratio 1.3] [--synth bin|bank]
   (exit 1 if auto/relocate exceed --max-ratio; --synth passes --upmix-synth to the adaptive renders, default: not passed)
D-140: bin (default) 2.65-3.14, bank 1.00-1.02 (2026-11-08)."""
import argparse, os, subprocess, sys, tempfile
import numpy as np, scipy.io.wavfile as wf, scipy.signal as sg
ap = argparse.ArgumentParser(); ap.add_argument("--hrtfctl", default=os.path.expanduser("~/.local/bin/hrtfctl"))
ap.add_argument("--blocks", default="64,128,256"); ap.add_argument("--max-ratio", type=float, default=None)
ap.add_argument("--synth", choices=["bin", "bank"], default=None); a = ap.parse_args()
sy = ["--upmix-synth", a.synth] if a.synth else []
sr = 48000; n = sr * 20; t = np.arange(n) / sr; rng = np.random.default_rng(11)
def harm(f0, k=12, decay=0.85): return sum((decay ** h) * np.sin(2 * np.pi * f0 * h * t + rng.uniform(0, 6.28)) for h in range(1, k + 1))
padL = sum(harm(f, 8) for f in (220, 277.2, 330)); padR = sum(harm(f * 1.003, 8) for f in (220, 277.2, 330))
bass = harm(55, 6) * 0.6
lead = harm(440 * (1 + 0.02 * np.sin(2 * np.pi * 0.5 * t)), 10) * 0.5 * (np.sin(2 * np.pi * 0.3 * t) > -0.3)
pos = 0.5 + 0.45 * np.sin(2 * np.pi * 0.1 * t); perc = np.zeros(n)
for k in range(0, n, sr // 4):
    L = sr // 12; m = min(L, n - k); perc[k:k + m] += rng.standard_normal(m) * np.exp(-np.arange(m) / (sr * 0.01)) * 0.8
bedL = sg.lfilter([1], [1, -0.9], rng.standard_normal(n)) * 0.15; bedR = sg.lfilter([1], [1, -0.9], rng.standard_normal(n)) * 0.15
Lc = padL * .12 + bass * .3 + lead * (1 - pos) * .25 + perc * .9 + bedL; Rc = padR * .12 + bass * .3 + lead * pos * .25 + perc * .1 + bedR
s = np.stack([Lc, Rc], 1); s /= np.abs(s).max() / 0.5
def ratio(y, B):
    y = y[sr:]; d2 = np.abs(np.diff(y, 2, axis=0)); idx = np.arange(len(d2)); edge = ((idx + sr) % B) < 2
    return float(d2[edge].mean() / d2[~edge].mean())
worst = 0.0
with tempfile.TemporaryDirectory() as d:
    i = os.path.join(d, "m.wav"); wf.write(i, sr, (s * 32767).astype(np.int16)); print(f"{'config':34s} edge/inner(d2)")
    r0 = sr; print(f"{'original':34s} {ratio(s, 128):.2f}")
    for B in [int(b) for b in a.blocks.split(",")]:
        for name, args, adaptive in (("relocate", ["--upmix-mode", "relocate", *sy], 1), ("auto", ["--upmix-mode", "auto", *sy], 1), ("upmix off", ["--upmix", "off"], 0)):
            o = os.path.join(d, "o.wav"); subprocess.run([a.hrtfctl, "render", "--layout", "stereo", *args, "--block", str(B), i, o], check=True, capture_output=True)
            _, y = wf.read(o); r = ratio(y, B); print(f"{name + ' B=' + str(B):34s} {r:.2f}")
            if adaptive: worst = max(worst, r)
if a.max_ratio is not None and worst > a.max_ratio: print(f"FAIL: worst adaptive ratio {worst:.2f} > {a.max_ratio}"); sys.exit(1)
