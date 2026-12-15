#!/usr/bin/env python3
"""Signals and analysis for e2e_surround.sh.  gen OUTDIR | slots REC REF SRC.json | chan WAV | align REC REF"""
import json, os, struct, sys
import numpy as np
sys.path.insert(0, os.environ["REPO_TOOLS"])
from m2_compare import read_wav
from e2e_compare import best_lag

FS = 48000
SLOT = FS  # 1 s per channel: 0.6 s noise burst, 0.4 s silence
LEAD = FS // 2

def wav(path, x):
    ch = x.shape[1]; d = x.astype("<f4").tobytes()
    h = struct.pack("<4sI4s4sIHHIIHH4sI", b"RIFF", 36 + len(d), b"WAVE", b"fmt ", 16, 3, ch, FS, FS * ch * 4, ch * 4, 32, b"data", len(d))
    open(path, "wb").write(h + d)

def burst(seed, n=int(0.6 * FS)):
    r = np.random.default_rng(seed)
    x = r.standard_normal(n) * 0.08
    f = 480
    w = np.ones(n); w[:f] = np.linspace(0, 1, f); w[-f:] = np.linspace(1, 0, f)
    return x * w

def per_channel(ch):
    x = np.zeros((LEAD + ch * SLOT + FS // 2, ch))
    for c in range(ch):
        a = LEAD + c * SLOT
        x[a:a + int(0.6 * FS), c] = burst(100 + c)
    return x

def gen(out):
    for ch in (2, 6, 8):
        x = per_channel(ch)
        wav(f"{out}/ch{ch}.wav", x)
        x.astype("<f4").tofile(f"{out}/ch{ch}.raw")
    for ch in (6, 8):
        x = per_channel(ch)
        # ALSA order: FL FR RL RR FC LFE [SL SR]
        perm = [0, 1, 4, 5, 2, 3] + ([6, 7] if ch == 8 else [])
        x[:, perm].astype("<f4").tofile(f"{out}/ch{ch}_alsa.raw")
    # stereo programme: L only, R only, mono centre, independent
    x = np.zeros((LEAD + 4 * SLOT + FS // 2, 2))
    n = int(0.6 * FS)
    for k, (l, r) in enumerate([(burst(1), 0), (0, burst(2)), (burst(3), burst(3)), (burst(4), burst(5))]):
        a = LEAD + k * SLOT
        x[a:a + n, 0] = l; x[a:a + n, 1] = r
    wav(f"{out}/st.wav", x)
    x.astype("<f4").tofile(f"{out}/st.raw")
    for ch in (6, 8):
        y = np.zeros((len(x), ch)); y[:, :2] = x
        wav(f"{out}/st_in{ch}.wav", y)
    # continuous noise for CPU
    r = np.random.default_rng(9)
    for ch in (2, 6, 8):
        (r.standard_normal((FS * 25, ch)) * 0.03).astype("<f4").tofile(f"{out}/noise{ch}.raw")

def rms(v):
    return float(np.sqrt(np.mean(v ** 2)))

def db(v):
    return 20 * np.log10(max(v, 1e-12))

def measure(seg):
    l, r = seg[:, 0], seg[:, 1]
    if max(rms(l), rms(r)) < 1e-6:
        return "silent"
    lags = range(-60, 61)
    c = [float(np.dot(l[60:-60], np.roll(r, -k)[60:-60])) for k in lags]
    itd = list(lags)[int(np.argmax(c))]  # >0: right ear later (source on the left)
    return f"ILD(L-R) {db(rms(l)) - db(rms(r)):+6.2f} dB  ITD {itd * 1e6 / FS:+5.0f} us  L {db(rms(l)):6.1f} R {db(rms(r)):6.1f}"

def slots(rec_p, ref_p, names):
    rec, _ = read_wav(rec_p); ref, _ = read_wav(ref_p)
    rec, ref = rec[:, :2].astype(float), ref[:, :2].astype(float)
    lag = best_lag(rec[:, 0] + rec[:, 1], ref[:, 0] + ref[:, 1])
    for k, nm in enumerate(names):
        a = LEAD + k * SLOT; b = a + int(0.7 * FS)
        m = measure(rec[a + lag:b + lag]) if 0 <= a + lag and b + lag <= len(rec) else "out of range"
        print(f"  {nm:4s} recorded: {m}\n       offline : {measure(ref[a:b])}")

def chan(p):
    x, _ = read_wav(p)
    pk = [db(float(np.max(np.abs(x[:, c])))) for c in range(x.shape[1])]
    print(f"{x.shape[1]} ch, peak dBFS per channel: " + " ".join(f"{v:.1f}" for v in pk))

if sys.argv[1] == "gen": gen(sys.argv[2])
elif sys.argv[1] == "slots": slots(sys.argv[2], sys.argv[3], sys.argv[4].split(","))
elif sys.argv[1] == "chan": chan(sys.argv[2])
