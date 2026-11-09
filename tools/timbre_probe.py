#!/usr/bin/env python3
"""Timbre probe: per-ear 1/6-octave response of the HRTF render versus PLAIN playback of the same pan (dB).
Usage: python3 tools/timbre_probe.py [--hrtfctl PATH] [--mode relocate|auto] [--azimuths 0,30,60] [--extra "--pinna-strength 0.5"]
Source: white noise, cp_lin pan (+az = left). Level-neutral: the 500-2000 Hz median is subtracted so only the SHAPE shows.
Look for: notches (negative dips) and humps above 4 kHz at az 0/30; far-ear roll-off is normal head shadow."""
import argparse, subprocess, tempfile, os
import numpy as np, scipy.io.wavfile as wf, scipy.signal as sg
ap = argparse.ArgumentParser()
ap.add_argument("--hrtfctl", default=os.path.expanduser("~/.local/bin/hrtfctl"))
ap.add_argument("--mode", default="relocate"); ap.add_argument("--azimuths", default="0,30,60")
ap.add_argument("--extra", default="")
a = ap.parse_args()
sr = 48000; n = sr * 12; rng = np.random.default_rng(5)
x = rng.standard_normal(n); x /= np.abs(x).max() * 3.5
centers = [250 * 2 ** (k / 6) for k in range(37)]
def pan(az):
    th = (1 - az / 90.0) * np.pi / 4; return np.cos(th), np.sin(th)
print("freq(kHz)  " + " ".join(f"{c/1000:4.1f}" for c in centers))
with tempfile.TemporaryDirectory() as d:
    for az in [int(v) for v in a.azimuths.split(",")]:
        gl, gr = pan(az); s = np.stack([x * gl, x * gr], 1)
        i = os.path.join(d, "i.wav"); o = os.path.join(d, "o.wav")
        wf.write(i, sr, (s * 32767).astype(np.int16))
        subprocess.run([a.hrtfctl, "render", "--layout", "stereo", "--upmix-mode", a.mode, *a.extra.split(), i, o], check=True, capture_output=True)
        _, y = wf.read(o); y = y[sr:sr + n - 2 * sr]; xs = x[sr:sr + len(y)]
        for ear, g, col in (("L", gl, 0), ("R", gr, 1)):
            if g < 0.15: continue
            f, Pxy = sg.csd(xs, y[:, col], fs=sr, nperseg=16384); _, Pxx = sg.welch(xs, fs=sr, nperseg=16384)
            H = np.abs(Pxy / Pxx); r = []
            for c in centers:
                m = (f >= c / 2 ** (1 / 12)) & (f < c * 2 ** (1 / 12))
                r.append(20 * np.log10(np.sqrt(np.mean(H[m] ** 2)) + 1e-12) - 20 * np.log10(g))
            r = np.array(r); c_ = np.array(centers); r -= np.median(r[(c_ >= 500) & (c_ <= 2000)])
            print(f"az{az:3d} {ear}    " + " ".join(f"{v:+4.0f}" for v in r))
