#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""location_eval.py - objective perceived-location error of rendered binaural output vs the
INTENDED direction of each source (location fidelity, D-028).

Subcommands
  eval MANIFEST_DIR OUTPUT_DIR --system NAME --json OUT.json [--pres-eq-from IMPULSE.wav] [--only RE]
        OUTPUT_DIR holds <item id>.wav (2-ch, ear signals, time-aligned with the item, any extra
        tail ignored). Plain headphone playback (bypass) = OUTPUT_DIR MANIFEST_DIR/items.
  report A.json [B.json ...] --md OUT.md      per-class and per-item tables, systems side by side
  gate --baseline BASE.json --candidate NEW.json [--max-gc-worsen 5] [--max-sd-worsen 1]
        [--max-lat-abs 10 --lat-classes 1_pan,3_binaural]   exit 1 on regression (regression gate)
  selftest MANIFEST_DIR [--pres-eq-from IMPULSE.wav]   renders every source IDEALLY at its intended
        direction (HRTF * presentation EQ) in Python and checks that the metric returns ~0 error
        (and the expected direction) - validates the estimator itself.

Method (per source s of an item; all sources are independent noises):
 1. Binaural transfer identification: H_ear(f) = S_{x,y_ear}(f) / S_{x,x}(f) (Welch, Hann,
    N = 8192 @ 44.1 kHz, 50 % overlap), x = the source's dry signal, y_ear = rendered ear signal.
    This is the best LINEAR path from that source to each ear, i.e. everything coherent with it
    (direct, ambience copies, matrix leakage) summed as the ear receives it. Other sources are
    uncorrelated and average out. Coherence gamma^2 is reported (low = smeared / decorrelated).
    Moving sources: the same on 0.3 s windows (N = 2048).
 2. Cues from H: ITD = lag of the band-limited (300-1400 Hz) interaural cross-correlation peak
    (|lag| <= 1 ms, 8x interpolated; + = left ear leads = source on the left); IACC = peak of the
    normalised 300 Hz-16 kHz interaural cross-correlation; ILD and per-ear log magnitude in 31
    one-ERB bands 300 Hz-16 kHz.
 3. Ideal = KEMAR HRTF at the intended direction times the presentation EQ (hrir_tools) - what a
    perfect renderer delivers. Errors vs ideal: dITD (us), ILD RMS error (dB), SD = per-ear
    log-spectral RMS distance with one broadband level offset removed (dB).
 4. Perceived direction proxy: template match over all 710 KEMAR directions of
      D = (dITD / 50us)^2 + mean_b (dILD_b / 2 dB)^2 + mean_{b,ear} (dS_b,ear / 3 dB)^2
    (dS level-offset-removed). Reported: estimated (az, el), great-circle error, lateral-angle
    error (interaural-polar), polar-angle error (only |lateral| <= 60), front/back flip (intended
    at least 15 deg off the frontal plane and the estimate on the other side), elevation error,
    SD to the BEST template (large = no plausible single HRTF direction: likely in-head / diffuse).
 This is a cue-distance model on a single generic head, NOT a validated perceptual model:
 it says where the cues point, not where a listener hears it. Weights are heuristic (about one
 JND per sigma); the self-test fixes the estimator's own floor.
"""
import argparse
import json
import os
import re
import sys

import numpy as np
import scipy.io.wavfile as wavfile
import scipy.signal as sig

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import hrir_tools as ht  # noqa: E402

SIG_ITD, SIG_ILD, SIG_S = 50e-6, 2.0, 3.0
F_LO, F_HI = 300.0, 16000.0
ITD_BAND = (300.0, 1400.0)


def erb_bands(f_lo=F_LO, f_hi=F_HI):
    e = lambda f: 21.4 * np.log10(1 + 0.00437 * f)  # noqa: E731
    ie = lambda z: (10 ** (z / 21.4) - 1) / 0.00437  # noqa: E731
    z = np.arange(e(f_lo), e(f_hi) + 1e-9, 1.0)
    return ie(z)


class Features:
    """Cue extraction on a fixed rfft grid of size n."""

    def __init__(self, fs, n):
        self.fs, self.n = fs, n
        self.f = np.fft.rfftfreq(n, 1 / fs)
        edges = erb_bands()
        self.band_idx = []
        for lo, hi in zip(edges[:-1], edges[1:]):
            idx = np.nonzero((self.f >= lo) & (self.f < hi))[0]
            if len(idx):
                self.band_idx.append(idx)
        self.centres = np.array([self.f[i].mean() for i in self.band_idx])
        self.w_itd = ((self.f >= ITD_BAND[0]) & (self.f <= ITD_BAND[1])).astype(float)
        self.w_bb = ((self.f >= F_LO) & (self.f <= F_HI)).astype(float)
        self.up = 8
        self.maxlag = int(round(1e-3 * fs * self.up))

    def _xcorr(self, G, w):
        r = np.fft.irfft(G * w, self.n * self.up) * self.up
        r = np.concatenate([r[-self.maxlag:], r[:self.maxlag + 1]])
        return r  # index i <-> lag (i - maxlag) / (fs * up)

    def cues(self, HL, HR):
        G = HL * np.conj(HR)
        r = self._xcorr(G, self.w_itd)
        lag = (np.argmax(r) - self.maxlag) / (self.fs * self.up)
        itd = -lag  # + = left ear leads
        rb = self._xcorr(G, self.w_bb)
        nrm = np.sqrt(np.sum(np.abs(HL) ** 2 * self.w_bb) * np.sum(np.abs(HR) ** 2 * self.w_bb)) * 2 / self.n
        iacc = float(np.max(np.abs(rb)) / nrm) if nrm > 0 else 0.0
        PL = np.array([np.mean(np.abs(HL[i]) ** 2) for i in self.band_idx])
        PR = np.array([np.mean(np.abs(HR[i]) ** 2) for i in self.band_idx])
        # Floor each band at 40 dB below the louder ear: a hard-panned (one-ear) signal gives a
        # finite ILD (KEMAR's own maximum is ~30 dB) instead of -inf.
        fl = np.maximum(PL, PR) * 1e-4 + 1e-30
        SL = 10 * np.log10(np.maximum(PL, fl))
        SR = 10 * np.log10(np.maximum(PR, fl))
        return dict(itd=itd, iacc=iacc, ild=SL - SR, S=np.stack([SL, SR]))


class Templates:
    def __init__(self, hs, n, eq_mag_n):
        self.hs = hs
        self.feat = Features(hs.fs, n)
        H = np.fft.rfft(hs.ir, n, axis=-1) * eq_mag_n[None, None, :]
        cs = [self.feat.cues(H[m, 0], H[m, 1]) for m in range(len(hs.az))]
        self.itd = np.array([c["itd"] for c in cs])
        self.iacc = np.array([c["iacc"] for c in cs])
        self.ild = np.stack([c["ild"] for c in cs])
        self.S = np.stack([c["S"] for c in cs])  # (M, 2, B)
        # ITD -> lateral (front horizontal plane, monotonic part) for the ITD-only lateral angle
        m = (np.abs(hs.el) < 1e-6) & ((hs.az <= 90.0) | (hs.az >= 270.0))
        lat = ht.wrap180(hs.az[m])
        o = np.argsort(self.itd[m])
        self.itd_lat = (self.itd[m][o], lat[o])

    def distances(self, c):
        dt = (c["itd"] - self.itd) / SIG_ITD
        di = np.mean(((c["ild"][None] - self.ild) / SIG_ILD) ** 2, axis=1)
        dS = c["S"][None] - self.S
        off = dS.mean(axis=(1, 2), keepdims=True)
        ds = np.mean(((dS - off) / SIG_S) ** 2, axis=(1, 2))
        return dt ** 2 + di + ds, np.sqrt(np.mean((dS - off) ** 2, axis=(1, 2)))

    def ideal(self, az, el):
        m = self.hs.nearest(az, el)
        return m

    def lat_from_itd(self, itd):
        x, y = self.itd_lat
        return float(np.interp(itd, x, y))


def transfer(x, Y, fs, n):
    """Welch cross-spectral estimate of the linear transfer x -> each column of Y."""
    nseg = min(n, len(x))
    _, Pxx = sig.welch(x, fs, "hann", nseg, nseg // 2, n, detrend=False)
    Hs, cohs = [], []
    for i in range(2):
        _, Pxy = sig.csd(x, Y[:, i], fs, "hann", nseg, nseg // 2, n, detrend=False)
        _, Pyy = sig.welch(Y[:, i], fs, "hann", nseg, nseg // 2, n, detrend=False)
        Hs.append(Pxy / np.maximum(Pxx, 1e-30))
        cohs.append(np.abs(Pxy) ** 2 / np.maximum(Pxx * Pyy, 1e-30))
    return Hs[0], Hs[1], cohs


def transfer_miso(Xs, Y, fs, n):
    """Multi-input (all sources of an item) Welch estimate: per bin H = Sxx^-1 Sxy, so the
    finite-sample correlation between independent sources does not leak one source's path
    into another's. Coherence reported per source = its partial share |H_k|^2 S_kk / S_yy."""
    K = len(Xs)
    kw = dict(fs=fs, window="hann", nperseg=n, noverlap=n // 2, nfft=n, detrend=False,
              return_onesided=True, boundary=None, padded=False)
    X = np.stack([sig.stft(x, **kw)[2] for x in Xs])  # (K, F, T)
    Yf = np.stack([sig.stft(Y[:, i], **kw)[2] for i in range(2)])  # (2, F, T)
    Sxx = np.einsum("aft,bft->fab", X, np.conj(X))
    Sxy = np.einsum("aft,eft->fae", np.conj(X), Yf)  # conj(X) Y
    Sxx_t = np.transpose(Sxx, (0, 2, 1))  # solve conj(Sxx) H = Sxy with conj convention
    reg = 1e-12 * np.trace(Sxx, axis1=1, axis2=2).real[:, None, None] * np.eye(K)[None]
    H = np.linalg.solve(Sxx_t + reg, Sxy)  # (F, K, 2)
    Syy = np.einsum("eft,eft->fe", Yf, np.conj(Yf)).real
    skk = np.einsum("fkk->fk", Sxx).real
    out = []
    for k in range(K):
        coh = [np.abs(H[:, k, e]) ** 2 * skk[:, k] / np.maximum(Syy[:, e], 1e-30) for e in range(2)]
        out.append((H[:, k, 0], H[:, k, 1], coh))
    return out


def score(T, c, az_t, el_t, coh=None):
    D, sd_all = T.distances(c)
    mb = int(np.argmin(D))
    out = dict(itd_us=1e6 * c["itd"], iacc=c["iacc"], ild_mean_db=float(np.mean(c["ild"])),
               est_az=float(ht.wrap180(T.hs.az[mb])), est_el=float(T.hs.el[mb]),
               sd_best_db=float(sd_all[mb]), lat_itd=T.lat_from_itd(c["itd"]))
    if coh is not None:
        out["coh"] = float(np.mean([np.mean(ci[T.feat.w_bb > 0]) for ci in coh]))
    if az_t is None:
        return out
    mt = T.ideal(az_t, el_t)
    lat_t, pol_t = ht.lateral_polar(az_t, el_t)
    lat_e, pol_e = ht.lateral_polar(T.hs.az[mb], T.hs.el[mb])
    xt = ht.unit(az_t, el_t)[0]
    xe = ht.unit(T.hs.az[mb], T.hs.el[mb])[0]
    out.update(
        az_t=float(ht.wrap180(az_t)), el_t=float(el_t),
        itd_t_us=1e6 * T.itd[mt], d_itd_us=1e6 * (c["itd"] - T.itd[mt]),
        ild_err_db=float(np.sqrt(np.mean((c["ild"] - T.ild[mt]) ** 2))),
        sd_db=float(sd_all[mt]), iacc_t=float(T.iacc[mt]),
        err_gc=float(ht.great_circle_deg(az_t, el_t, T.hs.az[mb], T.hs.el[mb])),
        err_lat=float(abs(lat_e - lat_t)),
        err_pol=float(abs(ht.wrap180(pol_e - pol_t))) if abs(lat_t) <= 60 else None,
        err_el=float(abs(T.hs.el[mb] - el_t)),
        fb_flip=bool(abs(xt) > np.sin(np.radians(15)) and np.sign(xe) != np.sign(xt)),
        D_t=float(D[mt]), D_best=float(D[mb]),
    )
    return out


def traj_at(traj, t):
    ts = [p[0] for p in traj]
    az = np.interp(t, ts, [p[1] for p in traj])
    el = np.interp(t, ts, [p[2] for p in traj])
    return float(az), float(el)


def read_wav(p):
    fs, y = wavfile.read(p)
    return fs, y.astype(np.float64)


def eval_item(item, mdir, Y, T_static, T_move, fs):
    res = []
    static = [s for s in item["sources"] if "traj" not in s]
    if len(static) > 1:
        xs = [read_wav(os.path.join(mdir, s["dry"]))[1] for s in static]
        n0 = min(len(x) for x in xs)
        xs = [x[:n0] for x in xs]
        Yc = Y[:n0] if len(Y) >= n0 else np.pad(Y, ((0, n0 - len(Y)), (0, 0)))
        for s, (HL, HR, coh) in zip(static, transfer_miso(xs, Yc, fs, T_static.feat.n)):
            r = score(T_static, T_static.feat.cues(HL, HR), s.get("az"), s.get("el"), coh)
            res.append(dict(source=s["id"], role=s["role"], enc=s["enc"], moving=False, **r))
        return res
    for s in item["sources"]:
        _, x = read_wav(os.path.join(mdir, s["dry"]))
        Yc = Y[:len(x)] if len(Y) >= len(x) else np.pad(Y, ((0, len(x) - len(Y)), (0, 0)))
        if "traj" in s:
            win = int(0.3 * fs)
            wins = []
            for st in range(0, len(x) - win + 1, win):
                HL, HR, coh = transfer(x[st:st + win], Yc[st:st + win], fs, T_move.feat.n)
                if np.sum(x[st:st + win] ** 2) <= 0:
                    continue
                az, el = traj_at(s["traj"], (st + win / 2) / fs)
                r = score(T_move, T_move.feat.cues(HL, HR), az, el, coh)
                r["t"] = (st + win / 2) / fs
                wins.append(r)
            agg = {k: float(np.mean([w[k] for w in wins if w.get(k) is not None]))
                   for k in ("err_gc", "err_lat", "err_el", "sd_db", "d_itd_us", "ild_err_db", "coh", "iacc")}
            pols = [w["err_pol"] for w in wins if w.get("err_pol") is not None]
            agg["err_pol"] = float(np.mean(pols)) if pols else None
            agg["fb_flip_rate"] = float(np.mean([w["fb_flip"] for w in wins]))
            agg["d_itd_us"] = float(np.mean([abs(w["d_itd_us"]) for w in wins]))
            agg["err_gc_max"] = float(np.max([w["err_gc"] for w in wins]))
            res.append(dict(source=s["id"], role=s["role"], enc=s["enc"], moving=True, windows=wins, **agg))
        else:
            HL, HR, coh = transfer(x, Yc, fs, T_static.feat.n)
            r = score(T_static, T_static.feat.cues(HL, HR), s.get("az"), s.get("el"), coh)
            res.append(dict(source=s["id"], role=s["role"], enc=s["enc"], moving=False, **r))
    return res


def load_setup(mdir, pres_eq_from):
    with open(os.path.join(mdir, "manifest.json")) as f:
        man = json.load(f)
    hs = ht.load_hrir(man["hrir"])
    pe = pres_eq_from if pres_eq_from else man.get("pres_eq_from")
    T = {}
    for n in (8192, 2048):
        mag, _, src = ht.presentation_eq(hs, n_fft=n, mono_render_wav=pe)
        T[n] = Templates(hs, n, mag)
    return man, hs, T[8192], T[2048], src


def cmd_eval(a):
    man, hs, Ts, Tm, src = load_setup(a.manifest_dir, a.pres_eq_from)
    only = re.compile(a.only) if a.only else None
    out = dict(system=a.system, outputs=os.path.abspath(a.output_dir), pres_eq=src, items=[])
    for it in man["items"]:
        if only and not only.search(it["id"]):
            continue
        p = os.path.join(a.output_dir, f"{it['id']}.wav")
        if not os.path.exists(p):
            print(f"MISSING {p}", file=sys.stderr)
            out["items"].append(dict(id=it["id"], cls=it["class"], missing=True))
            continue
        fs, Y = read_wav(p)
        if fs != hs.fs or Y.ndim != 2 or Y.shape[1] != 2:
            raise SystemExit(f"{p}: need 2-ch at {hs.fs} Hz")
        r = eval_item(it, a.manifest_dir, Y, Ts, Tm, fs)
        out["items"].append(dict(id=it["id"], cls=it["class"], desc=it["desc"], sources=r))
        if a.verbose:
            for s in r:
                if s["role"] == "target":
                    print(f"{it['id']:34s} {s['source']:7s} gc {s['err_gc']:6.1f} lat {s['err_lat']:5.1f} "
                          f"sd {s['sd_db']:5.2f}", file=sys.stderr)
    with open(a.json, "w") as f:
        json.dump(out, f, indent=1)
    print(f"{a.system}: {len(out['items'])} items -> {a.json}")


# ---------------------------------------------------------------- reporting
def class_summary(res):
    by = {}
    for it in res["items"]:
        if it.get("missing"):
            continue
        for s in it["sources"]:
            if s["role"] != "target":
                continue
            by.setdefault(it["cls"], []).append(s)
    rows = {}
    for cls, ss in sorted(by.items()):
        def m(k, absval=False):
            v = [abs(x[k]) if absval else x[k] for x in ss if x.get(k) is not None]
            return float(np.mean(v)) if v else float("nan")
        fb = [x.get("fb_flip_rate", float(x.get("fb_flip", False))) for x in ss
              if "fb_flip" in x or "fb_flip_rate" in x]
        rows[cls] = dict(n=len(ss), gc=m("err_gc"), lat=m("err_lat"), pol=m("err_pol"), el=m("err_el"),
                         fb=float(np.mean(fb)) if fb else float("nan"), sd=m("sd_db"),
                         ditd=m("d_itd_us", True), ild=m("ild_err_db"), coh=m("coh"))
    return rows


def ambience_summary(res):
    rows = []
    for it in res["items"]:
        for s in it.get("sources", []):
            if s["role"] == "ambience":
                rows.append(s)
    if not rows:
        return None
    return dict(iacc=float(np.mean([r["iacc"] for r in rows])),
                abs_ild=float(np.mean([abs(r["ild_mean_db"]) for r in rows])),
                abs_itd=float(np.mean([abs(r["itd_us"]) for r in rows])),
                est=[(r["est_az"], r["est_el"]) for r in rows])


def fmt(v, p=1):
    if v is None or (isinstance(v, float) and np.isnan(v)):
        return "-"
    return f"{v:.{p}f}"


def cmd_report(a):
    R = []
    for p in a.results:
        with open(p) as f:
            R.append(json.load(f))
    L = []
    L.append("### Per class (target sources; mean over items)\n")
    L.append("gc = great-circle error of the template-matched direction (deg); lat = lateral-angle error; "
             "pol = polar-angle error (|lateral| <= 60 only); el = elevation error; FB = front/back flip rate; "
             "SD = log-spectral distance to the ideal render (dB, level-removed); |dITD| (us); ILD = RMS ILD "
             "error (dB); coh = linear coherence source->ears.\n")
    L.append("| class | system | n | gc | lat | pol | el | FB | SD | abs dITD | ILD | coh |")
    L.append("|---|---|---|---|---|---|---|---|---|---|---|---|")
    sums = [(r["system"], class_summary(r)) for r in R]
    classes = sorted({c for _, s in sums for c in s})
    for c in classes:
        for name, s in sums:
            if c in s:
                x = s[c]
                L.append(f"| {c} | {name} | {x['n']} | {fmt(x['gc'])} | {fmt(x['lat'])} | {fmt(x['pol'])} | "
                         f"{fmt(x['el'])} | {fmt(x['fb'], 2)} | {fmt(x['sd'], 2)} | {fmt(x['ditd'], 0)} | "
                         f"{fmt(x['ild'], 2)} | {fmt(x['coh'], 2)} |")
    L.append("\n### Ambience sources (decorrelated L/R beds in mixtures)\n")
    L.append("| system | mean IACC | mean abs ILD (dB) | mean abs ITD (us) |")
    L.append("|---|---|---|---|")
    for r in R:
        s = ambience_summary(r)
        if s:
            L.append(f"| {r['system']} | {s['iacc']:.2f} | {s['abs_ild']:.1f} | {s['abs_itd']:.0f} |")
    L.append("\n### Per item / source: intended -> estimated direction (az, el), gc error, SD\n")
    hdr = "| item | src | intended |" + "".join(f" {r['system']} |" for r in R)
    L.append(hdr)
    L.append("|---|---|---|" + "---|" * len(R))
    idx = [{(it["id"], s["source"]): s for it in r["items"] for s in it.get("sources", [])} for r in R]
    for it in R[0]["items"]:
        for s in it.get("sources", []):
            if s["role"] != "target":
                continue
            key = (it["id"], s["source"])
            if s.get("moving"):
                intended = "moving"
            else:
                intended = f"({s['az_t']:.0f},{s['el_t']:.0f})"
            cells = []
            for d in idx:
                x = d.get(key)
                if x is None:
                    cells.append("-")
                elif x.get("moving"):
                    cells.append(f"gc {x['err_gc']:.0f} (max {x['err_gc_max']:.0f}) FB {x['fb_flip_rate']:.2f} "
                                 f"SD {x['sd_db']:.1f}")
                else:
                    fl = " FB!" if x["fb_flip"] else ""
                    cells.append(f"({x['est_az']:.0f},{x['est_el']:.0f}) gc {x['err_gc']:.0f}{fl} SD {x['sd_db']:.1f}")
            L.append(f"| {it['id']} | {s['source']} | {intended} |" + "".join(f" {c} |" for c in cells))
    txt = "\n".join(L) + "\n"
    if a.md:
        with open(a.md, "w") as f:
            f.write(txt)
    print(txt)


def cmd_gate(a):
    with open(a.baseline) as f:
        B = json.load(f)
    with open(a.candidate) as f:
        C = json.load(f)
    bi = {(it["id"], s["source"]): s for it in B["items"] for s in it.get("sources", []) if s["role"] == "target"}
    fails = []
    for it in C["items"]:
        for s in it.get("sources", []):
            if s["role"] != "target":
                continue
            b = bi.get((it["id"], s["source"]))
            if b is None:
                continue
            if s["err_gc"] > b["err_gc"] + a.max_gc_worsen:
                fails.append(f"{it['id']}/{s['source']}: gc {b['err_gc']:.1f} -> {s['err_gc']:.1f}")
            if s["sd_db"] > b["sd_db"] + a.max_sd_worsen:
                fails.append(f"{it['id']}/{s['source']}: SD {b['sd_db']:.2f} -> {s['sd_db']:.2f}")
            if not s.get("moving") and s["fb_flip"] and not b["fb_flip"]:
                fails.append(f"{it['id']}/{s['source']}: new front/back flip")
            if a.max_lat_abs is not None and it["cls"] in a.lat_classes.split(",") and s["err_lat"] > a.max_lat_abs:
                fails.append(f"{it['id']}/{s['source']}: lateral error {s['err_lat']:.1f} > {a.max_lat_abs}")
    for x in fails:
        print("FAIL", x)
    print(f"gate: {len(fails)} failure(s) ({C['system']} vs {B['system']})")
    sys.exit(1 if fails else 0)


def cmd_selftest(a):
    man, hs, Ts, Tm, src = load_setup(a.manifest_dir, a.pres_eq_from)
    _, e_fir, _ = ht.presentation_eq(hs, n_fft=32768, mono_render_wav=a.pres_eq_from or man.get("pres_eq_from"))
    e_fir = e_fir[:16384]
    worst = dict(gc=0.0, sd=0.0, itd=0.0)
    n_ok = 0
    for it in man["items"]:
        for s in it["sources"]:
            if s["role"] != "target" or "traj" in s:
                continue
            fs, x = read_wav(os.path.join(a.manifest_dir, s["dry"]))
            m = hs.nearest(s["az"], s["el"])
            Y = np.stack([sig.fftconvolve(sig.fftconvolve(x, hs.ir[m, i])[:len(x)], e_fir)[:len(x)]
                          for i in range(2)], 1)
            # The self-test checks the estimator: the reference is the measured direction the
            # ideal render used. Targets off the KEMAR grid (D-240: cp_lin pan image targets,
            # e.g. 16.9 deg) are quantised to it here (<= 2.5 deg at el 0); `eval` keeps the
            # exact target.
            sq = dict(s, az=float(ht.wrap180(hs.az[m])), el=float(hs.el[m]))
            r = eval_item(dict(sources=[sq]), a.manifest_dir, Y, Ts, Tm, fs)[0]
            worst["gc"] = max(worst["gc"], r["err_gc"])
            worst["sd"] = max(worst["sd"], r["sd_db"])
            worst["itd"] = max(worst["itd"], abs(r["d_itd_us"]))
            n_ok += r["err_gc"] < 1e-6
            if r["err_gc"] > 1e-6 or r["sd_db"] > 0.5:
                print(f"  {it['id']}/{s['id']}: gc {r['err_gc']:.1f} sd {r['sd_db']:.2f} dITD {r['d_itd_us']:.0f}")
    print(f"selftest: {n_ok} sources exact; worst gc {worst['gc']:.1f} deg, SD {worst['sd']:.2f} dB, "
          f"|dITD| {worst['itd']:.0f} us (presentation EQ: {src})")
    sys.exit(0 if worst["gc"] < 1e-6 and worst["sd"] < 0.5 else 1)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sp = ap.add_subparsers(dest="cmd", required=True)
    e = sp.add_parser("eval")
    e.add_argument("manifest_dir")
    e.add_argument("output_dir")
    e.add_argument("--system", required=True)
    e.add_argument("--json", required=True)
    e.add_argument("--pres-eq-from", default=None)
    e.add_argument("--only", default=None)
    e.add_argument("-v", "--verbose", action="store_true")
    r = sp.add_parser("report")
    r.add_argument("results", nargs="+")
    r.add_argument("--md", default=None)
    g = sp.add_parser("gate")
    g.add_argument("--baseline", required=True)
    g.add_argument("--candidate", required=True)
    g.add_argument("--max-gc-worsen", type=float, default=5.0)
    g.add_argument("--max-sd-worsen", type=float, default=1.0)
    g.add_argument("--max-lat-abs", type=float, default=None)
    g.add_argument("--lat-classes", default="1_pan,3_binaural")
    s = sp.add_parser("selftest")
    s.add_argument("manifest_dir")
    s.add_argument("--pres-eq-from", default=None)
    a = ap.parse_args()
    {"eval": cmd_eval, "report": cmd_report, "gate": cmd_gate, "selftest": cmd_selftest}[a.cmd](a)


if __name__ == "__main__":
    main()
