#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""hrir_tools.py - shared helpers for the location-fidelity tools
(tools/make_game_stereo_signals.py, tools/location_eval.py).

* load_hrir(path): reads the project's `.hrir` file (format: tools/sofa2hrir.py docstring and
  crates/hrtf-core/src/sofa.rs): magic b"HRIRF64\\0", u32 version=1, u32 M, u32 R(=2), u32 N,
  f64 fs, u32 name_len + UTF-8 name, f64 positions[M][3] (azimuth deg CCW from front, +90 = LEFT,
  elevation deg up +, distance m), f64 ir[M][R][N] (receiver 0 = left ear). Little-endian, no padding.
  MIT KEMAR normal pinna: M = 710, N = 512, fs = 44100, elevations -40..90 in 10 deg rings.
* presentation EQ ("E_pres"): the common (both-ear) filter the listener's ears get on top of the
  raw HRTF. The renderer applies its diffuse-field EQ (D-017) and a level scalar; for the metric
  to compare like with like, ideal references are HRTF(d) * E_pres, and the generator's binaural
  class is encoded with the same E_pres (so a perfect passthrough equals the ideal). E_pres is
  measured from the renderer itself (an impulse rendered with `hrtfctl render --layout mono`,
  which places it at (0,0)); fallback: our own diffuse-field EQ (cos(el)-weighted mean of |H|^2).
  Only |E_pres| matters (it is applied to both ears; ITD/ILD are unaffected by it).
* geometry helpers (unit vectors, lateral/polar angles, great-circle error).
"""
import struct

import numpy as np

MAGIC = b"HRIRF64\0"


class HrirSet:
    def __init__(self, name, fs, pos, ir):
        self.name = name
        self.fs = fs
        self.pos = pos  # (M, 3): az, el, dist
        self.ir = ir  # (M, 2, N)

    @property
    def az(self):
        return self.pos[:, 0]

    @property
    def el(self):
        return self.pos[:, 1]

    def nearest(self, az, el):
        """Index of the measurement closest (great circle) to (az, el) in degrees."""
        u = unit(az, el)
        U = unit(self.az, self.el)
        return int(np.argmax(U @ u))


def load_hrir(path):
    with open(path, "rb") as f:
        b = f.read()
    if b[:8] != MAGIC:
        raise ValueError(f"{path}: not an HRIRF64 file")
    off = 8
    ver, M, R, N = struct.unpack_from("<4I", b, off)
    off += 16
    if ver != 1 or R != 2:
        raise ValueError(f"{path}: unsupported version {ver} / R {R}")
    (fs,) = struct.unpack_from("<d", b, off)
    off += 8
    (nl,) = struct.unpack_from("<I", b, off)
    off += 4
    name = b[off:off + nl].decode("utf-8")
    off += nl
    pos = np.frombuffer(b, "<f8", M * 3, off).reshape(M, 3).copy()
    off += M * 3 * 8
    ir = np.frombuffer(b, "<f8", M * 2 * N, off).reshape(M, 2, N).copy()
    off += M * 2 * N * 8
    if off != len(b):
        raise ValueError(f"{path}: size mismatch ({len(b) - off} trailing bytes)")
    pos[:, 0] = np.mod(pos[:, 0], 360.0)
    return HrirSet(name, fs, pos, ir)


# ---------------------------------------------------------------- geometry
def unit(az, el):
    """SOFA convention: x front, y left, z up. Degrees in, (..., 3) out."""
    a = np.radians(np.asarray(az, dtype=float))
    e = np.radians(np.asarray(el, dtype=float))
    return np.stack([np.cos(e) * np.cos(a), np.cos(e) * np.sin(a), np.sin(e)], axis=-1)


def lateral_polar(az, el):
    """Interaural-polar coordinates (deg): lateral in [-90, 90] (+left), polar in (-180, 180]
    (0 front, 90 up, 180 back) - the cone of confusion is constant lateral."""
    u = unit(az, el)
    lat = np.degrees(np.arcsin(np.clip(u[..., 1], -1, 1)))
    pol = np.degrees(np.arctan2(u[..., 2], u[..., 0]))
    return lat, pol


def great_circle_deg(az1, el1, az2, el2):
    d = np.sum(unit(az1, el1) * unit(az2, el2), axis=-1)
    return np.degrees(np.arccos(np.clip(d, -1, 1)))


def wrap180(a):
    return (np.asarray(a, dtype=float) + 180.0) % 360.0 - 180.0


# ---------------------------------------------------------------- signals / filters
def pink_noise(n, fs, rng, f_lo=60.0, f_hi=18000.0, rms_db=-20.0):
    X = np.fft.rfft(rng.standard_normal(n))
    f = np.fft.rfftfreq(n, 1 / fs)
    g = np.zeros_like(f)
    band = (f >= f_lo) & (f <= f_hi)
    g[band] = 1 / np.sqrt(f[band])
    x = np.fft.irfft(X * g, n)
    return x * (10 ** (rms_db / 20) / np.sqrt(np.mean(x ** 2)))


def smooth_log(f, mag2, frac=12):
    """Fractional-octave smoothing of a power spectrum (Hann-free boxcar in log f)."""
    out = np.empty_like(mag2)
    lo = f * 2 ** (-0.5 / frac)
    hi = f * 2 ** (0.5 / frac)
    c = np.concatenate([[0.0], np.cumsum(mag2)])
    i0 = np.searchsorted(f, lo, "left")
    i1 = np.maximum(np.searchsorted(f, hi, "right"), i0 + 1)
    out[:] = (c[i1] - c[i0]) / (i1 - i0)
    return out


def minphase_from_mag(mag, n_fft):
    """Minimum-phase FIR (length n_fft) from a magnitude sampled on rfftfreq(n_fft)."""
    logm = np.log(np.maximum(mag, 1e-12))
    full = np.concatenate([logm, logm[-2:0:-1]])
    cep = np.fft.ifft(full).real
    w = np.zeros(n_fft)
    w[0] = 1
    w[1:n_fft // 2] = 2
    w[n_fft // 2] = 1
    h = np.fft.ifft(np.exp(np.fft.fft(cep * w))).real
    return h


def diffuse_eq_mag(hs, n_fft, cap_db=24.0):
    """Own diffuse-field EQ magnitude (fallback when no renderer measurement is given):
    1/sqrt(cos(el)/ring-count weighted mean of both-ear |H|^2), 1/6-oct smoothed, boost capped."""
    H = np.fft.rfft(hs.ir, n_fft, axis=-1)
    P = np.mean(np.abs(H) ** 2, axis=1)  # (M, F)
    w = np.cos(np.radians(hs.el))
    for e in np.unique(hs.el):
        m = hs.el == e
        w[m] /= m.sum()
    w = np.maximum(w, 1e-3 / len(w))
    df = (w[:, None] * P).sum(0) / w.sum()
    f = np.fft.rfftfreq(n_fft, 1 / hs.fs)
    df = smooth_log(f, df, 6)
    mag = 1 / np.sqrt(np.maximum(df, 1e-12))
    ref = np.median(mag[(f > 200) & (f < 400)])
    mag = np.minimum(mag, ref * 10 ** (cap_db / 20))
    return mag / np.sqrt(np.mean(mag[(f > 500) & (f < 2000)] ** 2))


def eq_from_mono_render(hs, out_lr, impulse_at, n_fft):
    """|E_pres| from an impulse rendered by `hrtfctl render --layout mono` (source at 0,0):
    E^2 = (|Y_L|^2 + |Y_R|^2) / (|H0_L|^2 + |H0_R|^2), 1/12-oct smoothed, normalised 500-2k."""
    m0 = hs.nearest(0.0, 0.0)
    s0 = max(0, impulse_at - 64)  # the renderer trims common HRIR lead (D-020): start early
    y = out_lr[s0:s0 + n_fft]
    if len(y) < n_fft:
        y = np.pad(y, ((0, n_fft - len(y)), (0, 0)))
    Y = np.fft.rfft(y, n_fft, axis=0)
    H0 = np.fft.rfft(hs.ir[m0], n_fft, axis=-1)
    f = np.fft.rfftfreq(n_fft, 1 / hs.fs)
    num = smooth_log(f, np.abs(Y[:, 0]) ** 2 + np.abs(Y[:, 1]) ** 2, 12)
    den = smooth_log(f, np.abs(H0[0]) ** 2 + np.abs(H0[1]) ** 2, 12)
    mag = np.sqrt(num / np.maximum(den, 1e-20))
    return mag / np.sqrt(np.mean(mag[(f > 500) & (f < 2000)] ** 2))


def presentation_eq(hs, n_fft=32768, mono_render_wav=None, impulse_at=100):
    """Returns (mag on rfftfreq(n_fft), min-phase FIR, source string)."""
    if mono_render_wav:
        import scipy.io.wavfile as wavfile
        fs, y = wavfile.read(mono_render_wav)
        if fs != hs.fs:
            raise ValueError(f"{mono_render_wav}: rate {fs} != HRIR rate {hs.fs}")
        mag = eq_from_mono_render(hs, y.astype(np.float64), impulse_at, n_fft)
        src = f"renderer mono-impulse measurement ({mono_render_wav})"
    else:
        mag = diffuse_eq_mag(hs, n_fft)
        src = "python diffuse-field EQ (fallback)"
    return mag, minphase_from_mag(mag, n_fft), src
