#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""make_test_signals.py - generate deterministic test signals for the HRTF renderer.

Usage:
    make_test_signals.py outdir

Writes 48 kHz, 32-bit IEEE float WAV files (WAVE_FORMAT_EXTENSIBLE, SubFormat
IEEE_FLOAT, hand-written header) plus a JSON description of each:
    pan_sweep_stereo.wav/.json  noise 100 Hz-12 kHz, constant-power pans + L->R sweep (10 s)
    tones_7_1.wav/.json         7.1 (FL FR FC LFE BL BR SL SR), one sine per channel per second (8 s)
    noise_7_1.wav/.json         same layout with band-limited noise bursts
    clicks_stereo.wav/.json     single-sample clicks cycling hard-left, centre, hard-right (4 s)
All peaks are <= 0.5 (-6 dBFS). Deterministic: np.random.default_rng(1234).
"""
import argparse
import json
import os
import struct
import sys

import numpy as np

FS = 48000
PEAK = 0.5
MASK_STEREO = 0x3
MASK_71 = 0x63F  # FL FR FC LFE BL BR SL SR
CH71 = ["FL", "FR", "FC", "LFE", "BL", "BR", "SL", "SR"]
# KSDATAFORMAT_SUBTYPE_IEEE_FLOAT 00000003-0000-0010-8000-00aa00389b71 (GUID little-endian layout)
SUBTYPE_FLOAT = struct.pack("<IHH", 3, 0x0000, 0x0010) + bytes.fromhex("800000aa00389b71")


def write_wav(path, data, mask):
    data = np.asarray(data, dtype="<f4")
    if data.ndim == 1:
        data = data[:, None]
    n, ch = data.shape
    if np.abs(data).max() > PEAK + 1e-6:
        raise SystemExit(f"make_test_signals: error: {path} peak {np.abs(data).max()} exceeds {PEAK}")
    payload = data.tobytes()
    fmt = struct.pack("<HHIIHHHHI", 0xFFFE, ch, FS, FS * ch * 4, ch * 4, 32, 22, 32, mask) + SUBTYPE_FLOAT
    assert len(fmt) == 40 and len(SUBTYPE_FLOAT) == 16
    riff_size = 4 + (8 + len(fmt)) + (8 + len(payload))
    with open(path, "wb") as f:
        f.write(b"RIFF" + struct.pack("<I", riff_size) + b"WAVE")
        f.write(b"fmt " + struct.pack("<I", len(fmt)) + fmt)
        f.write(b"data" + struct.pack("<I", len(payload)) + payload)


def bandlimited_noise(rng, n, lo, hi):
    x = rng.standard_normal(n)
    X = np.fft.rfft(x)
    f = np.fft.rfftfreq(n, 1.0 / FS)
    X[(f < lo) | (f > hi)] = 0
    y = np.fft.irfft(X, n)
    return y / np.abs(y).max()


def fade_window(n, fade_n):
    w = np.ones(n)
    if fade_n > 0 and n >= 2 * fade_n:
        r = 0.5 - 0.5 * np.cos(np.pi * (np.arange(fade_n) + 0.5) / fade_n)
        w[:fade_n] = r
        w[-fade_n:] = r[::-1]
    return w


def make_pan_sweep(outdir):
    rng = np.random.default_rng(1234)
    n = 10 * FS
    src = bandlimited_noise(rng, n, 100.0, 12000.0) * PEAK
    out = np.zeros((n, 2))
    segs = []
    fade = int(0.010 * FS)
    fixed = [(0, 1, "hard_left", 0.0), (1, 2, "centre", np.pi / 4), (2, 3, "hard_right", np.pi / 2)]
    for s, e, label, phi in fixed:
        a, b = s * FS, e * FS
        w = fade_window(b - a, fade)
        out[a:b, 0] = src[a:b] * np.cos(phi) * w
        out[a:b, 1] = src[a:b] * np.sin(phi) * w
        segs.append(dict(start_s=float(s), end_s=float(e), label=label, phi_start=phi, phi_end=phi))
    segs.append(dict(start_s=3.0, end_s=4.0, label="silence", phi_start=0.0, phi_end=0.0))
    a, b = 4 * FS, 10 * FS
    phi = np.linspace(0, np.pi / 2, b - a, endpoint=False)
    # fades only at outer sweep edges (start/end of the sweep segment)
    w = fade_window(b - a, fade)
    out[a:b, 0] = src[a:b] * np.cos(phi) * w
    out[a:b, 1] = src[a:b] * np.sin(phi) * w
    segs.append(dict(start_s=4.0, end_s=10.0, label="sweep_L_to_R", phi_start=0.0, phi_end=float(np.pi / 2)))
    write_wav(os.path.join(outdir, "pan_sweep_stereo.wav"), out, MASK_STEREO)
    with open(os.path.join(outdir, "pan_sweep_stereo.json"), "w") as f:
        json.dump(dict(sample_rate=FS, segments=segs), f, indent=2)


def make_71(outdir, name, noise):
    rng = np.random.default_rng(1234)
    freqs = {"FL": 500, "FR": 600, "FC": 700, "LFE": 50, "BL": 800, "BR": 900, "SL": 1000, "SR": 1100}
    out = np.zeros((8 * FS, 8))
    segs = []
    fade = int(0.020 * FS)
    for i, ch in enumerate(CH71):
        a, b = i * FS, (i + 1) * FS
        t = np.arange(FS) / FS
        if noise:
            lo, hi = (20.0, 100.0) if ch == "LFE" else (200.0, 12000.0)
            sig = bandlimited_noise(rng, FS, lo, hi) * PEAK
            seg = dict(channel=i, label=ch, start_s=float(i), end_s=float(i + 1), band_hz=[lo, hi])
        else:
            sig = PEAK * np.sin(2 * np.pi * freqs[ch] * t)
            seg = dict(channel=i, label=ch, start_s=float(i), end_s=float(i + 1), freq_hz=freqs[ch])
        out[a:b, i] = sig * fade_window(FS, fade)
        segs.append(seg)
    write_wav(os.path.join(outdir, name + ".wav"), out, MASK_71)
    with open(os.path.join(outdir, name + ".json"), "w") as f:
        json.dump(dict(sample_rate=FS, channel_order=CH71, segments=segs), f, indent=2)


def make_clicks(outdir):
    out = np.zeros((4 * FS, 2))
    pans = [("hard_left", 0.0), ("centre", np.pi / 4), ("hard_right", np.pi / 2)]
    clicks = []
    k = 0
    while True:
        idx = int(round((0.1 + 0.25 * k) * FS))
        if idx >= out.shape[0]:
            break
        label, phi = pans[k % 3]
        out[idx, 0] = 0.5 * np.cos(phi)
        out[idx, 1] = 0.5 * np.sin(phi)
        clicks.append(dict(sample=idx, time_s=idx / FS, label=label, phi=phi))
        k += 1
    write_wav(os.path.join(outdir, "clicks_stereo.wav"), out, MASK_STEREO)
    with open(os.path.join(outdir, "clicks_stereo.json"), "w") as f:
        json.dump(dict(sample_rate=FS, clicks=clicks), f, indent=2)


def main():
    ap = argparse.ArgumentParser(description="Generate HRTF renderer test signals")
    ap.add_argument("outdir", help="output directory (created if missing)")
    args = ap.parse_args()
    os.makedirs(args.outdir, exist_ok=True)
    make_pan_sweep(args.outdir)
    make_71(args.outdir, "tones_7_1", noise=False)
    make_71(args.outdir, "noise_7_1", noise=True)
    make_clicks(args.outdir)
    print(f"wrote test signals to {args.outdir}")


if __name__ == "__main__":
    main()
