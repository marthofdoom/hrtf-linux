#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""analyze_binaural.py - measure ILD/ITD of a rendered stereo WAV against a segment description.

Usage:
    analyze_binaural.py out.wav segments.json [--skip-ms 50]

out.wav: stereo, 32-bit float (format 3 or extensible float) or 16-bit PCM.
segments.json: from make_test_signals.py. Either {"segments": [{start_s,end_s,label,
phi_start,phi_end}, ...]} or {"clicks": [{sample,label,...}, ...]}.

Per segment (trimmed by --skip-ms at both ends): L/R RMS dBFS, ILD = L - R (dB),
ITD (microseconds) from the peak of the L/R cross-correlation within +-1.0 ms (FFT),
and the normalised correlation peak. Sign: POSITIVE ITD means the LEFT signal LEADS
(arrives earlier). Sweep segments also print 0.5 s sub-windows. Clicks: ITD/ILD in
[click, click+10 ms) and pre-echo energy in the 5 ms before the click (dB rel. window energy).
"""
import argparse
import json
import struct
import sys

import numpy as np

MAXLAG_S = 1.0e-3
EPS = 1e-30


def die(msg):
    print(f"analyze_binaural: error: {msg}", file=sys.stderr)
    sys.exit(1)


def read_wav(path):
    with open(path, "rb") as f:
        b = f.read()
    if len(b) < 12 or b[:4] != b"RIFF" or b[8:12] != b"WAVE":
        die("not a RIFF/WAVE file")
    pos = 12
    fmt = None
    data = None
    while pos + 8 <= len(b):
        cid = b[pos:pos + 4]
        size = struct.unpack_from("<I", b, pos + 4)[0]
        body = pos + 8
        if cid == b"fmt ":
            if size < 16:
                die("fmt chunk too short")
            tag, ch, sr, _, _, bits = struct.unpack_from("<HHIIHH", b, body)
            if tag == 0xFFFE:
                if size < 40:
                    die("extensible fmt chunk too short")
                tag = struct.unpack_from("<H", b, body + 24)[0]  # first 2 bytes of SubFormat GUID
            fmt = (tag, ch, sr, bits)
        elif cid == b"data":
            end = min(body + size, len(b))  # tolerate truncated/streamed size
            data = b[body:end]
            break
        pos = body + size + (size & 1)
    if fmt is None or data is None:
        die("missing fmt or data chunk")
    tag, ch, sr, bits = fmt
    if ch != 2:
        die(f"expected 2 channels, got {ch}")
    if tag == 3 and bits == 32:
        x = np.frombuffer(data[:len(data) // 4 * 4], dtype="<f4").astype(np.float64)
    elif tag == 1 and bits == 16:
        x = np.frombuffer(data[:len(data) // 2 * 2], dtype="<i2").astype(np.float64) / 32768.0
    else:
        die(f"unsupported format tag={tag} bits={bits} (need float32 or PCM16)")
    x = x[:len(x) // 2 * 2].reshape(-1, 2)
    return x, sr


def db(v):
    return 10 * np.log10(max(v, EPS))


def rms_db(x):
    return db(float(np.mean(x * x))) if x.size else float("nan")


def itd_corr(l, r, sr):
    """Return (itd_us, normalised_peak). Positive ITD = left leads."""
    n = len(l)
    if n < 8:
        return float("nan"), float("nan")
    nfft = 1 << (2 * n - 1).bit_length()
    L = np.fft.rfft(l, nfft)
    R = np.fft.rfft(r, nfft)
    cc = np.fft.irfft(np.conj(L) * R, nfft)  # cc[k] = sum l[n] r[n+k]; peak at k>0 => r delayed => left leads
    maxlag = int(round(MAXLAG_S * sr))
    lags = np.arange(-maxlag, maxlag + 1)
    vals = cc[lags % nfft]
    norm = np.sqrt(np.sum(l * l) * np.sum(r * r))
    if norm < EPS:
        return float("nan"), float("nan")
    i = int(np.argmax(vals))
    k = float(lags[i])
    # parabolic refinement
    if 0 < i < len(vals) - 1:
        y0, y1, y2 = vals[i - 1], vals[i], vals[i + 1]
        den = y0 - 2 * y1 + y2
        if den != 0:
            k += 0.5 * (y0 - y2) / den
    return k / sr * 1e6, float(vals[i] / norm)


def measure(x, sr):
    l, r = x[:, 0], x[:, 1]
    lr, rr = rms_db(l), rms_db(r)
    itd, c = itd_corr(l, r, sr)
    return lr, rr, lr - rr, itd, c


def fmt_row(label, m):
    return f"{label:<26s} {m[0]:9.2f} {m[1]:9.2f} {m[2]:8.2f} {m[3]:10.1f} {m[4]:7.3f}"


HEADER = f"{'label':<26s} {'L dBFS':>9s} {'R dBFS':>9s} {'ILD dB':>8s} {'ITD us':>10s} {'corr':>7s}"


def main():
    ap = argparse.ArgumentParser(description="Measure ILD/ITD of a rendered binaural WAV")
    ap.add_argument("wav")
    ap.add_argument("segments")
    ap.add_argument("--skip-ms", type=float, default=50.0, help="trim at both segment ends (default 50)")
    args = ap.parse_args()

    x, sr = read_wav(args.wav)
    with open(args.segments) as f:
        spec = json.load(f)
    pk = np.abs(x).max()
    print(f"file: {args.wav}  {len(x)} frames @ {sr} Hz  ({len(x) / sr:.3f} s)")
    print(f"overall peak: {db(pk * pk):.2f} dBFS")
    print("ITD sign: positive = left leads")
    skip = int(round(args.skip_ms * 1e-3 * sr))

    if "segments" in spec:
        print(HEADER)
        for s in spec["segments"]:
            a = int(round(s["start_s"] * sr)) + skip
            b = int(round(s["end_s"] * sr)) - skip
            if b <= a or b > len(x):
                print(f"{s['label']:<26s} (segment out of range / empty after trim: {a}..{b} of {len(x)})")
                continue
            print(fmt_row(s["label"], measure(x[a:b], sr)))
            if abs(s.get("phi_end", 0) - s.get("phi_start", 0)) > 1e-12:
                w = int(0.5 * sr)
                t = a
                while t + w <= b:
                    print(fmt_row(f"  {t / sr:6.2f}-{(t + w) / sr:6.2f} s", measure(x[t:t + w], sr)))
                    t += w
    elif "clicks" in spec:
        print(f"{'click':<26s} {'ILD dB':>8s} {'ITD us':>10s} {'corr':>7s} {'pre-echo dB':>12s}")
        win = int(round(0.010 * sr))
        pre = int(round(0.005 * sr))
        for c in spec["clicks"]:
            i = int(c["sample"])
            if i + win > len(x) or i - pre < 0:
                print(f"{c.get('label', i)} @ {i}: out of range")
                continue
            w = x[i:i + win]
            m = measure(w, sr)
            e_win = float(np.sum(w * w))
            e_pre = float(np.sum(x[i - pre:i] ** 2))
            print(f"{c.get('label', '?') + ' @' + str(i):<26s} {m[2]:8.2f} {m[3]:10.1f} {m[4]:7.3f} {db(e_pre / max(e_win, EPS)):12.2f}")
    else:
        die('JSON has neither "segments" nor "clicks"')


if __name__ == "__main__":
    main()
