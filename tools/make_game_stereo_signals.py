#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""make_game_stereo_signals.py - reference "game stereo" test items with KNOWN intended directions.

Usage:
    make_game_stereo_signals.py OUTDIR [--hrir data/hrtf/MIT_KEMAR_normal_pinna.hrir]
        [--pres-eq-from mono_impulse_render.wav] [--seed 1] [--only REGEX]

Writes OUTDIR/items/<id>.wav (stereo f32, the "game output"), OUTDIR/dry/<id>__<src>.wav
(each source's dry mono signal, needed by tools/location_eval.py to identify that source's
binaural transfer) and OUTDIR/manifest.json (class, encoding, intended direction / trajectory
per source). Rate = the HRIR set's own rate (44.1 kHz for KEMAR) so the renderer does not
resample and the metric's templates are the raw measurements.

Classes (directions: SOFA azimuth deg, +90 = LEFT, 180 = behind; elevation deg up +):
 1_pan      amplitude-panned mono sources. Laws: cp_lin (constant power, pan angle linear in
            azimuth: phi = pi/4 (1 - az/90), gL = cos phi, gR = sin phi - the law the current
            upmix inverts), cp_sin (constant power, pan position = sin(az), i.e. the lateral
            component of the direction, as vector/"x-component" panners do), lin (-6 dB centre:
            gL = (1+p)/2, gR = (1-p)/2, p = az/90; = FAudio/X3DAudio stereo: speakers at +-90, gain
            linear in angle), oal_basic (OpenAL Soft default stereo decode), pw51dm (game renders
            5.0, PipeWire downmixes to stereo). Plus distance variants (attenuation + 1-pole LPF;
            intended direction unchanged).
            INTENDED DIRECTION OF A cp_lin PAN (D-240): the pan's headphone image, az_image =
            90 * t * (c + (1 - c) t^2), t = az_world / 90 (the pan position), c = --pan-center
            (default 0.5 = the renderer's default pan image law; 1 = the pre-D-240 targets,
            az_image = az_world, manifest identical to the old one). Applies to every target
            source encoded "pan:cp_lin*" in any class (static and the moving sweep); the game's
            signal is the same for every c, the manifest keeps the pan's `az_world`. Other pan
            laws and the class-2 proxies keep their world / true 3D direction as the target.
 2_proxy    sources BEHIND / ABOVE the listener as the stereo path delivers them: plain panners
            (lateral position only, rear folded to front, height ignored) with an assumed rear
            proxy (2nd-order LPF, attenuation, more reverb - NOT verified as an engine default),
            OpenAL Soft basic (rear = front at -3.4 dB, verified from source), and 5.0 game mixes
            downmixed by PipeWire (phase-free matrix). Intended = the true 3D direction.
            Information-limited by construction: no stereo decoder can recover it.
 3_binaural binaural stereo from the KEMAR HRIRs (what an in-game HRTF/"headphone mode" outputs),
            times the presentation EQ (hrir_tools.presentation_eq) so a perfect passthrough equals
            the ideal render. Front/rear/elevated/lateral.
 4_matrix   UHJ 2-channel (Gerzon 1985 / Wikipedia "Ambisonic UHJ format", FuMa W = 1/sqrt2) and
            Dolby Pro Logic II / Pro Logic (Dolby Surround) matrix encodes of sources at known
            directions (coefficients cited in docs/DESIGN-upmix-v2.md). j = +90 deg phase shift
            (ideal, offline Hilbert transform).
 5_mix      2-3 simultaneous sources of different classes + decorrelated ambience (and a
            footstep-like burst train over a steady source, for the onset rule).
 6_moving   moving sources (amplitude-panned sweep, binaural circle, binaural front->back).
 7_v2       upmix v2 keep-path stress (Stage 1.1): binaural bursts after silence / after a pan,
            binaural + own reverb DRR sweep (+10..-10 dB), band-disjoint binaural/pan mixtures.

Every source is independent noise (pink 60 Hz-18 kHz, -20 dBFS RMS unless noted), which lets the
metric estimate each source's own binaural transfer by cross-spectral (Wiener) identification.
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

DUR = 3.0
DUR_MOVE = 6.0


# ---------------------------------------------------------------- encoders
def pan_gains(az, law):
    """Stereo gains (gL, gR) for a source at azimuth az (deg, +left) under `law`.
    Rear azimuths are folded to the front for the az-linear laws (stereo has no rear)."""
    a = ht.wrap180(az)
    if law == "cp_sin":
        p = np.sin(np.radians(a))
    else:
        af = np.sign(a) * (180 - abs(a)) if abs(a) > 90 else a  # fold rear to front
        p = af / 90.0
    p = float(np.clip(p, -1, 1))
    if law in ("cp_lin", "cp_sin"):
        phi = np.pi / 4 * (1 - p)
        return np.cos(phi), np.sin(phi)
    if law == "lin":
        return (1 + p) / 2, (1 - p) / 2
    raise ValueError(law)


def oal_basic_gains(az):
    """OpenAL Soft default stereo ("basic"): first-order ambisonic decode, alc/panning.cpp
    StereoConfig N3D rows L = {0.5, +0.288675, 0.0552306} (W, Y, X); source W=1, Y=sqrt3 sin az,
    X=sqrt3 cos az => gL = 0.5 + 0.5 sin az + 0.0957 cos az (rear = front mirror, -3.4 dB)."""
    a = np.radians(az)
    k = 0.0552306 * np.sqrt(3)
    return 0.5 + 0.5 * np.sin(a) + k * np.cos(a), 0.5 - 0.5 * np.sin(a) + k * np.cos(a)


def pw_downmix51(ch):
    """PipeWire 1.4.2 audioconvert default 5.x -> stereo (channelmix-ops.c, clev = slev = 0.7071,
    MATRIX_NORMAL, no phase): L = FL + 0.707 FC + 0.707 SL, R = FR + 0.707 FC + 0.707 SR."""
    c = 0.70710678
    return np.stack([ch["L"] + c * ch["C"] + c * ch["Ls"], ch["R"] + c * ch["C"] + c * ch["Rs"]], 1)


def lpf(x, fs, fc, order=1):
    b, a = sig.butter(order, fc / (fs / 2))
    return sig.lfilter(b, a, x)


def reverb_ir(fs, rng, rt60=0.6, length=0.7):
    n = int(length * fs)
    t = np.arange(n) / fs
    env = np.exp(-6.9078 * t / rt60)
    irs = []
    for _ in range(2):
        h = lpf(rng.standard_normal(n), fs, 6000, 2) * env
        h[: int(0.008 * fs)] = 0  # 8 ms pre-delay: no overlap with the direct sound
        irs.append(h / np.sqrt(np.sum(h ** 2)))
    return irs


class Enc:
    def __init__(self, hs, e_fir, rng):
        self.hs, self.fs, self.e, self.rng = hs, hs.fs, e_fir, rng

    def ear_pair(self, x2):
        """Apply the presentation EQ to a (n, 2) binaural signal (same filter both ears)."""
        n = len(x2)
        return np.stack([sig.fftconvolve(x2[:, i], self.e)[:n] for i in range(2)], 1)

    def binaural(self, s, az, el):
        m = self.hs.nearest(az, el)
        n = len(s)
        y = np.stack([sig.fftconvolve(s, self.hs.ir[m, i])[:n] for i in range(2)], 1)
        return self.ear_pair(y), (float(self.hs.az[m]), float(self.hs.el[m]))

    def binaural_moving(self, s, traj_fn, seg=1024):
        """Overlap-add of Hann-windowed segments (50 %), each convolved with the HRIR nearest
        to the trajectory at the segment centre (sqrt-free: Hann^1 at 50 % sums to 1)."""
        n = len(s)
        hop = seg // 2
        win = np.hanning(seg + 1)[:seg]
        L = self.hs.ir.shape[2]
        y = np.zeros((n + seg + L, 2))
        for st in range(-hop, n, hop):
            idx = np.arange(st, st + seg)
            ok = (idx >= 0) & (idx < n)
            frame = np.zeros(seg)
            frame[ok] = s[idx[ok]] * win[ok]
            tc = (st + seg / 2) / self.fs
            az, el = traj_fn(tc)
            m = self.hs.nearest(az, el)
            for i in range(2):
                o = np.convolve(frame, self.hs.ir[m, i])
                a0 = st
                lo = max(0, -a0)
                y[a0 + lo:a0 + len(o), i] += o[lo:]
        return self.ear_pair(y[:n])

    def pan(self, s, az, law):
        gl, gr = pan_gains(az, law)
        return np.stack([gl * s, gr * s], 1)


def j90(x):
    """+90 deg phase shift of every frequency component (cos -> -sin), ideal (offline)."""
    return -np.imag(sig.hilbert(x))


def uhj2(s, az, el=0.0):
    """2-channel UHJ (Gerzon 1985; coefficients as Wikipedia 'Ambisonic UHJ format'), FuMa
    B-format: W = s/sqrt2, X = s cos az cos el, Y = s sin az cos el (Z not carried by 2ch UHJ).
        S = 0.9396926 W + 0.1855740 X
        D = j(-0.3420201 W + 0.5098604 X) + 0.6554516 Y
        L = 0.5 (S + D),  R = 0.5 (S - D)"""
    a, e = np.radians(az), np.radians(el)
    W = s / np.sqrt(2)
    X = s * np.cos(a) * np.cos(e)
    Y = s * np.sin(a) * np.cos(e)
    S = 0.9396926 * W + 0.1855740 * X
    D = j90(-0.3420201 * W + 0.5098604 * X) + 0.6554516 * Y
    return np.stack([0.5 * (S + D), 0.5 * (S - D)], 1)


SPK5 = {"L": 30.0, "R": -30.0, "C": 0.0, "Ls": 110.0, "Rs": -110.0}


def pairwise_5ch(s, az):
    """Constant-power pairwise panning of a source onto the 5.0 ring (BS.775 angles)."""
    names = sorted(SPK5, key=lambda k: SPK5[k] % 360)
    angs = [SPK5[k] % 360 for k in names]
    a = az % 360
    out = {k: np.zeros_like(s) for k in SPK5}
    for i in range(len(names)):
        a0, a1 = angs[i], angs[(i + 1) % len(names)]
        span = (a1 - a0) % 360
        d = (a - a0) % 360
        if d <= span + 1e-9:
            t = d / span
            out[names[i]] += np.cos(t * np.pi / 2) * s
            out[names[(i + 1) % len(names)]] += np.sin(t * np.pi / 2) * s
            return out
    raise RuntimeError("unreachable")


def dpl2(ch):
    """Dolby Pro Logic II matrix encode, Dolby patent US8280743B2: Lt = L + m(-3 dB) C
    - j[m(-1.2 dB) Ls + m(-6.2 dB) Rs], Rt = R + m(-3 dB) C + j[m(-1.2 dB) Rs + m(-6.2 dB) Ls]
    (-1.2 dB = 0.871, -6.2 dB = 0.490; the widely quoted 0.8718/0.4899 = sqrt(.76)/sqrt(.24))."""
    c = 0.70710678
    lt = ch["L"] + c * ch["C"] - j90(0.8718 * ch["Ls"] + 0.4899 * ch["Rs"])
    rt = ch["R"] + c * ch["C"] + j90(0.4899 * ch["Ls"] + 0.8718 * ch["Rs"])
    return np.stack([lt, rt], 1)


def dpl1_surround(s, fs):
    """Dolby Surround / Pro Logic (I) mono surround S, band-limited 100 Hz-7 kHz as the encoder
    does: Lt = +j 0.7071 S, Rt = -j 0.7071 S (Wikipedia 'Matrix decoder' table; L, R, C silent)."""
    b, a = sig.butter(2, [100 / (fs / 2), 7000 / (fs / 2)], "bandpass")
    sb = sig.lfilter(b, a, s)
    c = 0.70710678
    return np.stack([c * j90(sb), -c * j90(sb)], 1)


def pan_image_az(az, c):
    """Image azimuth of a cp_lin pan at pan position az/90 (D-240, spatial.rs `pan_image`)."""
    t = float(np.clip(az / 90.0, -1.0, 1.0))
    return 90.0 * t * (c + (1.0 - c) * t * t)


# ---------------------------------------------------------------- item construction
class Builder:
    def __init__(self, outdir, hs, enc, rng, only, pan_center=0.5):
        self.out, self.hs, self.enc, self.rng = outdir, hs, enc, rng
        self.pan_center = pan_center
        self.items = []
        self.only = re.compile(only) if only else None
        os.makedirs(os.path.join(outdir, "items"), exist_ok=True)
        os.makedirs(os.path.join(outdir, "dry"), exist_ok=True)

    def noise(self, dur=DUR, rms_db=-20.0):
        return ht.pink_noise(int(dur * self.hs.fs), self.hs.fs, self.rng, rms_db=rms_db)

    def add(self, iid, cls, desc, stereo, sources):
        """sources: list of dict(id, dry, role, az, el | traj, enc)."""
        if self.only and not self.only.search(iid):
            return
        fs = int(self.hs.fs)
        wavfile.write(os.path.join(self.out, "items", f"{iid}.wav"), fs, stereo.astype(np.float32))
        meta = []
        for s in sources:
            p = f"dry/{iid}__{s['id']}.wav"
            wavfile.write(os.path.join(self.out, p), fs, s["dry"].astype(np.float32))
            m = {k: v for k, v in s.items() if k != "dry"}
            m["dry"] = p
            if (self.pan_center != 1.0 and m.get("role") == "target"
                    and str(m.get("enc", "")).startswith("pan:cp_lin")):
                c = self.pan_center
                if "traj" in m:  # piecewise-linear world trajectory -> dense image trajectory
                    m["traj_world"] = m["traj"]
                    ts = np.linspace(m["traj"][0][0], m["traj"][-1][0], 73)
                    tw = m["traj"]
                    m["traj"] = [[float(t), pan_image_az(float(np.interp(t, [q[0] for q in tw], [q[1] for q in tw])), c),
                                  float(np.interp(t, [q[0] for q in tw], [q[2] for q in tw]))] for t in ts]
                else:
                    m["az_world"] = m["az"]
                    m["az"] = pan_image_az(m["az"], c)
            meta.append(m)
        peak = float(np.max(np.abs(stereo)))
        self.items.append({"id": iid, "class": cls, "desc": desc, "file": f"items/{iid}.wav",
                           "peak": peak, "sources": meta})

    def write_manifest(self, extra):
        with open(os.path.join(self.out, "manifest.json"), "w") as f:
            json.dump(dict(extra, items=self.items), f, indent=1)


def build_all(b):
    hs, enc, fs = b.hs, b.enc, b.hs.fs

    # ---- class 1: amplitude panned
    for law in ("cp_lin", "cp_sin", "lin"):
        for az in (0, 10, 20, 30, 45, 60, 75, 90, -30, -60, -90):
            s = b.noise()
            b.add(f"pan_{law}_az{az:+d}", "1_pan", f"{law} pan at az {az}", enc.pan(s, az, law),
                  [dict(id="s", dry=s, role="target", az=float(az), el=0.0, enc=f"pan:{law}")])
    for az in (0, 30, 60, 90, -45):
        s = b.noise()
        gl, gr = oal_basic_gains(az)
        b.add(f"pan_oal_basic_az{az:+d}", "1_pan", f"OpenAL Soft basic stereo at az {az}",
              np.stack([gl * s, gr * s], 1),
              [dict(id="s", dry=s, role="target", az=float(az), el=0.0, enc="pan:oal_basic")])
    for az in (0, 15, 30, 60, -30):
        s = b.noise()
        b.add(f"pan_pw51dm_az{az:+d}", "1_pan", f"5.0 pairwise pan at az {az}, PipeWire downmix",
              pw_downmix51(pairwise_5ch(s, az)),
              [dict(id="s", dry=s, role="target", az=float(az), el=0.0, enc="pan:pw51dm")])
    for az, att, fc in ((30, -12, 4000), (-60, -18, 2500), (0, -9, 6000)):
        s = b.noise()
        d = lpf(s, fs, fc) * 10 ** (att / 20)
        b.add(f"pan_dist_az{az:+d}", "1_pan", f"cp_lin pan az {az}, distance {att} dB + LPF {fc} Hz",
              enc.pan(d, az, "cp_lin"),
              [dict(id="s", dry=s, role="target", az=float(az), el=0.0, enc="pan:cp_lin+dist")])

    # ---- class 2: rear/height via the common stereo proxy
    for az, el, law in ((180, 0, "cp_lin"), (150, 0, "cp_lin"), (120, 0, "cp_sin"), (-135, 0, "cp_sin"),
                        (-150, 0, "cp_lin"), (0, 50, "cp_lin"), (60, 40, "cp_sin")):
        s = b.noise()
        mq = hs.nearest(az, el)  # intended = the measured KEMAR direction nearest to (az, el)
        rear = abs(ht.wrap180(az)) > 90
        lat = float(ht.lateral_polar(az, el)[0])
        dry = lpf(s, fs, 3000, 2) * 10 ** (-4 / 20) if rear else s
        st = enc.pan(dry, lat, law) if law == "cp_sin" else enc.pan(dry, az if el == 0 else lat, law)
        irs = reverb_ir(fs, b.rng)
        wet_db = -6 if rear else -15
        wet = np.stack([sig.fftconvolve(s, h)[:len(s)] for h in irs], 1) * 10 ** (wet_db / 20) * 0.7
        b.add(f"proxy_az{az:+d}_el{el:+d}", "2_proxy",
              f"stereo panner proxy for ({az},{el}): {law} lateral pan"
              + (", LPF 3 kHz -4 dB, reverb -6 dB" if rear else ", reverb -15 dB (height dropped)"),
              st + wet, [dict(id="s", dry=s, role="target", az=float(hs.az[mq]), el=float(hs.el[mq]),
                              enc=f"proxy:{law}")])

    for az in (180, 150, -120):
        s = b.noise()
        gl, gr = oal_basic_gains(az)
        b.add(f"proxy_oal_basic_az{az:+d}", "2_proxy", f"OpenAL Soft basic stereo, source behind at az {az}",
              np.stack([gl * s, gr * s], 1),
              [dict(id="s", dry=s, role="target", az=float(az), el=0.0, enc="pan:oal_basic")])
    for az in (110, -110, 145, 180):
        s = b.noise()
        b.add(f"proxy_pw51dm_az{az:+d}", "2_proxy", f"5.0 pairwise pan at az {az}, PipeWire downmix",
              pw_downmix51(pairwise_5ch(s, az)),
              [dict(id="s", dry=s, role="target", az=float(az), el=0.0, enc="pan:pw51dm")])

    # ---- class 3: binaural (KEMAR)
    for az, el in ((0, 0), (30, 0), (60, 0), (90, 0), (120, 0), (150, 0), (180, 0), (-30, 0), (-90, 0),
                   (-150, 0), (0, 40), (30, 40), (150, 40), (180, 40), (0, -30), (45, -30), (0, 90),
                   (90, 30), (-120, 20)):
        s = b.noise()
        y, (maz, mel) = enc.binaural(s, az, el)
        b.add(f"bin_az{az:+d}_el{el:+d}", "3_binaural", f"KEMAR binaural at measured ({maz:.1f},{mel:.0f})", y,
              [dict(id="s", dry=s, role="target", az=maz, el=mel, enc="binaural:kemar")])

    # ---- class 4: matrix encodes
    for az in (0, 45, 90, 135, 180, -90, -135):
        s = b.noise()
        b.add(f"uhj_az{az:+d}", "4_matrix", f"2-ch UHJ at az {az}", uhj2(s, az),
              [dict(id="s", dry=s, role="target", az=float(az), el=0.0, enc="uhj2")])
    for az in (30, 0, -30, 110, -110, 180, 145):
        s = b.noise()
        b.add(f"dpl2_az{az:+d}", "4_matrix", f"Pro Logic II encode of a 5.0 pairwise pan at az {az}",
              dpl2(pairwise_5ch(s, az)),
              [dict(id="s", dry=s, role="target", az=float(az), el=0.0, enc="dpl2")])
    s = b.noise()
    b.add("dpl1_surround", "4_matrix", "Dolby Surround / Pro Logic mono surround (intended: behind)",
          dpl1_surround(s, fs), [dict(id="s", dry=s, role="target", az=180.0, el=0.0, enc="dpl1:S")])

    # ---- class 5: mixtures (+ decorrelated ambience, -30 dBFS per channel = DAR +10 dB per source)
    def amb(level_db=-30.0):
        a_l, a_r = b.noise(rms_db=level_db), b.noise(rms_db=level_db)
        return np.stack([a_l, a_r], 1), [
            dict(id="ambL", dry=a_l, role="ambience", az=None, el=None, enc="ambience:L"),
            dict(id="ambR", dry=a_r, role="ambience", az=None, el=None, enc="ambience:R")]

    s1, s2 = b.noise(), b.noise()
    y2, (maz, mel) = enc.binaural(s2, 150, 0)
    A, am = amb()
    b.add("mix_pan45_bin150_amb", "5_mix", "cp_lin pan +45 + KEMAR binaural 150 + ambience",
          enc.pan(s1, 45, "cp_lin") + y2 + A,
          [dict(id="pan", dry=s1, role="target", az=45.0, el=0.0, enc="pan:cp_lin"),
           dict(id="bin", dry=s2, role="target", az=maz, el=mel, enc="binaural:kemar")] + am)
    s1, s2 = b.noise(), b.noise()
    A, am = amb()
    b.add("mix_pan-30_pan60_amb", "5_mix", "two cp_lin pans (-30, +60) + ambience",
          enc.pan(s1, -30, "cp_lin") + enc.pan(s2, 60, "cp_lin") + A,
          [dict(id="panA", dry=s1, role="target", az=-30.0, el=0.0, enc="pan:cp_lin"),
           dict(id="panB", dry=s2, role="target", az=60.0, el=0.0, enc="pan:cp_lin")] + am)
    s1, s2 = b.noise(), b.noise()
    y1, d1 = enc.binaural(s1, 120, 0)
    y2, d2 = enc.binaural(s2, -60, 0)
    A, am = amb()
    b.add("mix_bin120_bin-60_amb", "5_mix", "two KEMAR binaural sources (120, -60) + ambience", y1 + y2 + A,
          [dict(id="binA", dry=s1, role="target", az=d1[0], el=d1[1], enc="binaural:kemar"),
           dict(id="binB", dry=s2, role="target", az=d2[0], el=d2[1], enc="binaural:kemar")] + am)
    s1, s2 = b.noise(), b.noise()
    A, am = amb()
    b.add("mix_uhj180_pan30_amb", "5_mix", "UHJ source at 180 + cp_lin pan +30 + ambience",
          uhj2(s1, 180) + enc.pan(s2, 30, "cp_lin") + A,
          [dict(id="uhj", dry=s1, role="target", az=180.0, el=0.0, enc="uhj2"),
           dict(id="pan", dry=s2, role="target", az=30.0, el=0.0, enc="pan:cp_lin")] + am)
    # footstep-like bursts (binaural, behind-left), +6 dB, over a steady centre source + ambience
    n = int(DUR * fs)
    gate = np.zeros(n)
    blen, ramp = int(0.06 * fs), int(0.005 * fs)
    env = np.ones(blen)
    env[:ramp] = np.sin(np.linspace(0, np.pi / 2, ramp)) ** 2
    env[-ramp:] = env[:ramp][::-1]
    for st in range(int(0.2 * fs), n - blen, int(0.35 * fs)):
        gate[st:st + blen] = env
    s1 = b.noise(rms_db=-14.0) * gate
    s2 = b.noise()
    y1, d1 = enc.binaural(s1, 160, 0)
    A, am = amb()
    b.add("mix_bursts_bin160_over_pan0", "5_mix", "binaural burst train at 160 (+6 dB) over cp_lin centre + ambience",
          y1 + enc.pan(s2, 0, "cp_lin") + A,
          [dict(id="bursts", dry=s1, role="target", az=d1[0], el=d1[1], enc="binaural:kemar"),
           dict(id="steady", dry=s2, role="target", az=0.0, el=0.0, enc="pan:cp_lin")] + am)
    s1, s2 = b.noise(), b.noise()
    A, am = amb(-26.0)
    b.add("mix_pan-60_dpl2rear_amb", "5_mix", "cp_lin pan -60 + PL II encode at +110 + ambience -26",
          enc.pan(s1, -60, "cp_lin") + dpl2(pairwise_5ch(s2, 110)) + A,
          [dict(id="pan", dry=s1, role="target", az=-60.0, el=0.0, enc="pan:cp_lin"),
           dict(id="dpl2", dry=s2, role="target", az=110.0, el=0.0, enc="dpl2")] + am)

    # ---- class 6: moving
    nm = int(DUR_MOVE * fs)
    s = ht.pink_noise(nm, fs, b.rng)
    t = np.arange(nm) / fs
    az_t = -90 + 180 * t / DUR_MOVE
    phi = np.pi / 4 * (1 - az_t / 90)
    b.add("move_pan_sweep", "6_moving", "cp_lin pan sweep -90 -> +90 over 6 s",
          np.stack([np.cos(phi) * s, np.sin(phi) * s], 1),
          [dict(id="s", dry=s, role="target", traj=[[0.0, -90.0, 0.0], [DUR_MOVE, 90.0, 0.0]], enc="pan:cp_lin")])
    s = ht.pink_noise(nm, fs, b.rng)
    b.add("move_bin_circle", "6_moving", "KEMAR binaural full circle 0 -> 360 (via left, behind) over 6 s",
          enc.binaural_moving(s, lambda tc: (360 * tc / DUR_MOVE, 0.0)),
          [dict(id="s", dry=s, role="target", traj=[[0.0, 0.0, 0.0], [DUR_MOVE, 360.0, 0.0]], enc="binaural:kemar")])
    s = ht.pink_noise(nm, fs, b.rng)
    b.add("move_bin_front_back_left", "6_moving", "KEMAR binaural 30 -> 150 (left side, front to back) over 6 s",
          enc.binaural_moving(s, lambda tc: (30 + 120 * tc / DUR_MOVE, 0.0)),
          [dict(id="s", dry=s, role="target", traj=[[0.0, 30.0, 0.0], [DUR_MOVE, 150.0, 0.0]], enc="binaural:kemar")])
    s = ht.pink_noise(nm, fs, b.rng)
    b.add("move_uhj_circle", "6_moving", "UHJ full circle 0 -> 360 over 6 s (per-sample direction)",
          uhj_moving(s, 360 * t / DUR_MOVE),
          [dict(id="s", dry=s, role="target", traj=[[0.0, 0.0, 0.0], [DUR_MOVE, 360.0, 0.0]], enc="uhj2")])

    # ---- class 7: upmix v2 keep-path stress (Stage 1.1, D-070..D-073). Appended LAST so the
    # rng draws of classes 1-6 (and their baseline numbers) are unchanged.
    n = int(DUR * fs)

    def bursts(period, tau, first=0.15):
        g = np.zeros(n)
        t = np.arange(int(8 * tau * fs))
        env = np.exp(-t / (tau * fs))
        for st in range(int(first * fs), n - len(t), int(period * fs)):
            g[st:st + len(t)] = env
        return g

    # binaural footstep-like bursts after silence
    s1 = b.noise(rms_db=-14.0) * bursts(0.5, 0.012)
    y1, d1 = enc.binaural(s1, -120, 0)
    b.add("v2_binburst_after_silence", "7_v2", "KEMAR binaural decaying bursts at -120 after silence", y1,
          [dict(id="s", dry=s1, role="target", az=d1[0], el=d1[1], enc="binaural:kemar")])
    # a panned burst, then (250 ms later) a binaural burst, alternating
    s1 = b.noise(rms_db=-14.0) * bursts(0.5, 0.012)
    s2 = b.noise(rms_db=-14.0) * bursts(0.5, 0.012, first=0.4)
    y2, d2 = enc.binaural(s2, -120, 0)
    b.add("v2_binburst_after_pan", "7_v2", "cp_lin pan +30 bursts, each followed 250 ms later by a binaural burst at -120",
          enc.pan(s1, 30, "cp_lin") + y2,
          [dict(id="pan", dry=s1, role="target", az=30.0, el=0.0, enc="pan:cp_lin"),
           dict(id="bin", dry=s2, role="target", az=d2[0], el=d2[1], enc="binaural:kemar")])
    # binaural source + its own decorrelated stereo reverb at a direct-to-reverb ratio
    s1 = b.noise()
    y1, d1 = enc.binaural(s1, 60, 0)
    irs = reverb_ir(fs, b.rng, rt60=0.6, length=0.7)
    rv = np.stack([sig.fftconvolve(s1, h)[:n] for h in irs], 1)
    pd, pr = np.mean(y1 ** 2), np.mean(rv ** 2)
    for drr in (10, 5, 0, -5, -10):
        g = np.sqrt(pd / pr / 10 ** (drr / 10))
        b.add(f"v2_bin60_rev_drr{drr:+d}", "7_v2", f"KEMAR binaural 60 + its own decorrelated reverb, DRR {drr:+d} dB",
              y1 + g * rv, [dict(id="s", dry=s1, role="target", az=d1[0], el=d1[1], enc="binaural:kemar")])
    # band-disjoint mixtures: binaural 135 below 2 kHz + cp_lin pan -30 above, and vice versa
    lp = sig.butter(8, 2000 / (fs / 2), output="sos")
    hp = sig.butter(8, 2000 / (fs / 2), btype="high", output="sos")
    for lab, (fb, fp) in (("binlo_panhi", (lp, hp)), ("panlo_binhi", (hp, lp))):
        s1, s2 = sig.sosfilt(fb, b.noise()), sig.sosfilt(fp, b.noise())
        y1, d1 = enc.binaural(s1, 135, 0)
        b.add(f"v2_{lab}", "7_v2", f"band-disjoint: binaural 135 ({'<' if lab[:3] == 'bin' else '>'} 2 kHz) + cp_lin pan -30 (other side of 2 kHz)",
              y1 + enc.pan(s2, -30, "cp_lin"),
              [dict(id="bin", dry=s1, role="target", az=d1[0], el=d1[1], enc="binaural:kemar"),
               dict(id="pan", dry=s2, role="target", az=-30.0, el=0.0, enc="pan:cp_lin")])


def uhj_moving(s, az_deg):
    a = np.radians(az_deg)
    W = s / np.sqrt(2)
    X = s * np.cos(a)
    Y = s * np.sin(a)
    S = 0.9396926 * W + 0.1855740 * X
    D = j90(-0.3420201 * W + 0.5098604 * X) + 0.6554516 * Y
    return np.stack([0.5 * (S + D), 0.5 * (S - D)], 1)


def main():
    here = os.path.dirname(os.path.abspath(__file__))
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("outdir")
    ap.add_argument("--hrir", default=os.path.join(here, "..", "data", "hrtf", "MIT_KEMAR_normal_pinna.hrir"))
    ap.add_argument("--pres-eq-from", default=None,
                    help="impulse (at sample 100) rendered by `hrtfctl render --layout mono` at the HRIR rate")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--only", default=None, help="regex on item ids")
    ap.add_argument("--pan-center", type=float, default=0.5,
                    help="pan image law of the cp_lin targets (D-240; 1 = pre-D-240 targets)")
    a = ap.parse_args()
    hs = ht.load_hrir(a.hrir)
    mag, e_fir, src = ht.presentation_eq(hs, mono_render_wav=a.pres_eq_from)
    # Keep the min-phase EQ short enough to be practical but cover its LF ringing.
    e_fir = e_fir[:16384]
    rng = np.random.default_rng(a.seed)
    b = Builder(a.outdir, hs, Enc(hs, e_fir, rng), rng, a.only, a.pan_center)
    build_all(b)
    b.write_manifest(dict(fs=hs.fs, hrir=os.path.abspath(a.hrir), hrir_name=hs.name, pres_eq=src,
                          pres_eq_from=os.path.abspath(a.pres_eq_from) if a.pres_eq_from else None,
                          seed=a.seed, pan_center=a.pan_center,
                          generator="tools/make_game_stereo_signals.py"))
    print(f"{len(b.items)} items -> {a.outdir} (presentation EQ: {src})")


if __name__ == "__main__":
    main()
