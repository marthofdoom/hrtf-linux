#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""upmix_class_probe.py - feasibility probe for the upmix-v2 per-band classifier (docs/DESIGN-upmix-v2.md §3).

Usage: upmix_class_probe.py MANIFEST_DIR [--block 128] [--smooth-ms 20] [--only REGEX]

Computes, on the SAME analysis the renderer has (rectangular 2B overlap-save frames, hop B, one-pole
smoothed per-bin cross-spectra, bark bands as in spatial.rs), per band and block:
  coh  = sum_k |C_k| / sqrt(P_L P_R)           (magnitude-sum coherence; 1 for one-channel content)
  ipd  = arg C_LR                              (inter-channel phase at the band, deg)
  tau  = arg(sum_k C_k conj(C_{k-1})) / dw     (phase SLOPE = inter-channel group delay, us)
  ild  = 10 log10(P_L / P_R)                   (dB)
stream-level binaural evidence (itd_evidence) and a prototype soft classification (thresholds below) into
  PAN  (coherent, ipd ~ 0, tau ~ 0)            -> relocatable
  TIME (coherent, |tau| > TAU_MIN)             -> binaural / time-panned: passthrough
  PHASE(coherent, |ipd| large, tau ~ 0)        -> matrix / anti-phase: passthrough (or decode)
  DIFF (low coherence)                         -> ambience
Prints, per item, the share of (band x block) energy in each class over bands above 300 Hz,
plus the stream-level ILD spread across bands (amplitude panning: same ILD in every band).
Offline prototype only (numpy); not the real-time code.
"""
import argparse
import json
import os
import re
import sys

import numpy as np
import scipy.io.wavfile as wavfile

COH_MIN = 0.85
IPD_MAX = 20.0  # deg
TAU_MIN = 60e-6  # s


def bark(f):
    return 13.0 * np.arctan(0.00076 * f) + 3.5 * np.arctan((f / 7500.0) ** 2)


def band_edges(bins, fs, nb=8):
    df = fs / (2.0 * (bins - 1))
    zmax = bark(fs / 2)
    e = [0]
    for i in range(1, nb):
        k = next((k for k in range(bins) if bark(k * df) >= zmax * i / nb), bins)
        if e[-1] < k < bins:
            e.append(k)
    e.append(bins)
    return e


def probe(x, fs, B, smooth_ms):
    n = len(x) // B
    a = np.exp(-B / (smooth_ms * 1e-3 * fs))
    bins = B + 1
    f = np.fft.rfftfreq(2 * B, 1 / fs)
    edges = band_edges(bins, fs)
    frame = np.zeros((2 * B, 2))
    C = np.zeros(bins, complex)
    PL = np.zeros(bins)
    PR = np.zeros(bins)
    rows = []
    for k in range(n):
        frame[:B] = frame[B:]
        frame[B:] = x[k * B:(k + 1) * B]
        XL = np.fft.rfft(frame[:, 0])
        XR = np.fft.rfft(frame[:, 1])
        C = a * C + (1 - a) * XL * np.conj(XR)
        PL = a * PL + (1 - a) * np.abs(XL) ** 2
        PR = a * PR + (1 - a) * np.abs(XR) ** 2
        for b in range(len(edges) - 1):
            lo, hi = edges[b], edges[b + 1]
            if f[lo] < 300.0:
                continue
            c = C[lo:hi].sum()
            pl, pr = PL[lo:hi].sum(), PR[lo:hi].sum()
            if pl + pr <= 1e-20:
                continue
            # magnitude-sum coherence: insensitive to the phase rotation an ITD causes across a band
            # (|sum C_k| cancels for a delayed pair); one-channel content (other side < -40 dB) is a
            # hard pan: coherent by definition.
            onech = min(pl, pr) < 1e-4 * max(pl, pr)
            if onech:
                coh = 1.0
            else:
                coh = np.sum(np.abs(C[lo:hi])) / np.sqrt(pl * pr + 1e-30)
            ipd = np.degrees(np.angle(c))
            # phase slope; band of 1 bin: use the neighbour below
            l0 = max(lo, 1)
            s = np.sum(C[l0:hi] * np.conj(C[l0 - 1:hi - 1]))
            # C = XL conj(XR); R delayed by tau (left leads) -> C ~ exp(+j w tau): slope +tau
            tau = np.angle(s) / (2 * np.pi * (f[1] - f[0]))  # + = left leads
            ild = 10 * np.log10((pl + 1e-30) / (pr + 1e-30))
            nrm = np.sqrt(pl * pr + 1e-30)
            rho_re = np.sum(C[lo:hi].real) / nrm
            rho_im = np.sum(np.abs(C[lo:hi].imag)) / nrm
            rows.append((k, b, pl + pr, coh, ipd, tau, ild, rho_re, rho_im, float(onech)))
    return np.array(rows)


def classify_purity(r):
    """Mixture-robust variant: amplitude panning of ANY number of sources (plus uncorrelated
    ambience) keeps every bin's cross-spectrum real and positive; time/phase cues make it complex.
    purity q = sum|Im C| / sum|C|. PAN-compatible band: q <= Q_MAX and Re > 0 (or one-channel)."""
    w, coh, rre, rim = r[:, 2], r[:, 3], r[:, 7], r[:, 8]
    onech = r[:, 9] > 0.5
    q = rim / np.maximum(np.abs(rre) + rim, 1e-12)
    pan = onech | ((q <= 0.25) & (rre > 0))
    weak = ~pan & (np.abs(rre) + rim < 0.3)  # little correlated content at all: diffuse
    tot = w.sum()
    return dict(PANc=float(w[pan].sum() / tot), NOTPAN=float(w[~pan & ~weak].sum() / tot),
                WEAK=float(w[weak].sum() / tot))


def itd_evidence(r, fs, block, win_s=0.5):
    """Stream-level binaural evidence per window: energy share of bands that are coherent
    (>= 0.6), have an inter-channel group delay 60-900 us, and whose louder channel leads
    (ITD and ILD agree, as a head does). Returns per-window shares."""
    w, coh, tau, ild = r[:, 2], r[:, 3], r[:, 5], r[:, 6]
    ev = (coh >= 0.6) & (np.abs(tau) > 60e-6) & (np.abs(tau) < 900e-6) & (np.sign(tau) == np.sign(ild)) \
        & (np.abs(ild) > 1.0)
    blocks = r[:, 0]
    nb = int(blocks.max()) + 1
    win = max(1, int(win_s * fs / block))
    out = []
    for s0 in range(0, nb - win + 1, win):
        m = (blocks >= s0) & (blocks < s0 + win)
        out.append(float(w[m & ev].sum() / max(w[m].sum(), 1e-30)))
    return out


def classify(r):
    w, coh, ipd, tau = r[:, 2], r[:, 3], r[:, 4], r[:, 5]
    coherent = coh >= COH_MIN
    timec = coherent & (np.abs(tau) > TAU_MIN)
    pan = coherent & ~timec & (np.abs(ipd) <= IPD_MAX)
    phase = coherent & ~timec & ~pan
    diff = ~coherent
    tot = w.sum()
    return {k: float(w[m].sum() / tot) for k, m in
            (("PAN", pan), ("TIME", timec), ("PHASE", phase), ("DIFF", diff))}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("manifest_dir")
    ap.add_argument("--block", type=int, default=128)
    ap.add_argument("--smooth-ms", type=float, default=20.0)
    ap.add_argument("--only", default=None)
    ap.add_argument("--json", default=None)
    a = ap.parse_args()
    man = json.load(open(os.path.join(a.manifest_dir, "manifest.json")))
    only = re.compile(a.only) if a.only else None
    out = []
    print(f"{'item':34s} {'class':10s}  PAN  TIME PHASE DIFF  ILD-spread(dB)  median|tau|us | purity: PANc NOTPAN WEAK")
    for it in man["items"]:
        if only and not only.search(it["id"]):
            continue
        fs, x = wavfile.read(os.path.join(a.manifest_dir, it["file"]))
        r = probe(x.astype(np.float64), fs, a.block, a.smooth_ms)
        c = classify(r)
        c.update(classify_purity(r))
        ev = itd_evidence(r, fs, a.block)
        c["ITDev_min"], c["ITDev_med"] = float(np.min(ev)), float(np.median(ev))
        # stream-level ILD spread: energy-weighted std of per-band mean ILD
        bands = np.unique(r[:, 1])
        ilds = [np.average(r[r[:, 1] == b, 6], weights=r[r[:, 1] == b, 2]) for b in bands]
        spread = float(np.std(ilds))
        mtau = float(np.median(np.abs(r[:, 5]))) * 1e6
        out.append(dict(id=it["id"], cls=it["class"], spread=spread, mtau=mtau, **c))
        print(f"{it['id']:34s} {it['class']:10s} {c['PAN']:.2f} {c['TIME']:.2f}  {c['PHASE']:.2f} {c['DIFF']:.2f}"
              f"  {spread:6.1f}  {mtau:7.0f}   | {c['PANc']:.2f} {c['NOTPAN']:.2f} {c['WEAK']:.2f}"
              f" | ITD-ev med {c['ITDev_med']:.2f} min {c['ITDev_min']:.2f}")
    if a.json:
        json.dump(out, open(a.json, "w"), indent=1)


if __name__ == "__main__":
    sys.exit(main())
