#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""e2e_compare.py - helper for tools/e2e_fakegame.sh (numpy only; reuses m2_compare.py's WAV reader).

  e2e_compare.py compare REC.wav REF.wav [--min-db -60]
      REC = pw-record of the null default sink's monitor (stereo, f32), REF = `hrtfctl render` of the played WAV.
      Aligns REC to REF by cross-correlation of the left ear (lag = capture offset + node latency, arbitrary
      because the recorder starts at an arbitrary cycle), then prints the null residual in dB re REF peak, the
      per-ear level difference and the lag. Exit 0 if residual < --min-db, 1 otherwise, 2 on error.
  e2e_compare.py peak REC.wav [--after SECONDS]   -> prints the peak of REC after SECONDS (silence check)
"""
import json
import os
import sys

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from m2_compare import read_wav  # noqa: E402


def db(x):
    return 20 * np.log10(max(float(x), 1e-12))


def best_lag(rec, ref):
    n = 1 << int(np.ceil(np.log2(len(rec) + len(ref))))
    c = np.fft.irfft(np.fft.rfft(rec, n) * np.conj(np.fft.rfft(ref, n)), n)
    lag = int(np.argmax(c))
    return lag - n if lag > n // 2 else lag


def compare(rec_p, ref_p, min_db):
    rec, r1 = read_wav(rec_p)
    ref, r2 = read_wav(ref_p)
    if r1 != r2 or rec.shape[1] < 2 or ref.shape[1] < 2:
        print(json.dumps({"error": f"format mismatch rec {rec.shape}@{r1} ref {ref.shape}@{r2}"}))
        return 2
    rec, ref = rec[:, :2].astype(np.float64), ref[:, :2].astype(np.float64)
    if np.max(np.abs(rec)) < 1e-6:
        print(json.dumps({"error": "recording is silent"}))
        return 1
    lag = best_lag(rec[:, 0], ref[:, 0])
    # trim the reference to its audible extent (drop the long HRIR tail of zeros) and compare there
    nz = np.nonzero(np.max(np.abs(ref), axis=1) > 1e-7)[0]
    a, b = nz[0], nz[-1] + 1
    seg = rec[a + lag:b + lag] if a + lag >= 0 and b + lag <= len(rec) else None
    if seg is None or len(seg) != b - a:
        print(json.dumps({"error": f"aligned segment out of range (lag {lag}, rec {len(rec)}, ref {a}..{b})"}))
        return 1
    r = ref[a:b]
    peak = np.max(np.abs(r))
    res = seg - r
    out = {
        "lag_samples": int(lag),
        "null_residual_db_re_peak": float(round(db(np.max(np.abs(res)) / peak), 1)),
        "null_residual_rms_db_re_rms": float(round(db(np.sqrt(np.mean(res ** 2)) / np.sqrt(np.mean(r ** 2))), 1)),
        "level_L_vs_ref_db": float(round(db(np.sqrt(np.mean(seg[:, 0] ** 2)) / np.sqrt(np.mean(r[:, 0] ** 2))), 3)),
        "level_R_vs_ref_db": float(round(db(np.sqrt(np.mean(seg[:, 1] ** 2)) / np.sqrt(np.mean(r[:, 1] ** 2))), 3)),
    }
    out["pass"] = bool(out["null_residual_db_re_peak"] < min_db)
    print(json.dumps(out))
    return 0 if out["pass"] else 1


def main(argv):
    if len(argv) >= 3 and argv[0] == "compare":
        md = float(argv[argv.index("--min-db") + 1]) if "--min-db" in argv else -60.0
        return compare(argv[1], argv[2], md)
    if len(argv) >= 2 and argv[0] == "peak":
        x, rate = read_wav(argv[1])
        t = float(argv[argv.index("--after") + 1]) if "--after" in argv else 0.0
        print(f"{float(np.max(np.abs(x[int(t * rate):]))) if len(x) > int(t * rate) else 0.0:.6f}")
        return 0
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
