#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""m2_compare.py - helpers for tools/m2_node_test.sh (numpy only).

  m2_compare.py pad IN.wav OUT.wav SECONDS
      copy a float WAV with SECONDS of trailing silence (pw-cat's end-of-file drain
      alters the last partial quantum, so the measured region must end in silence)
  m2_compare.py shift IN.wav OUT.wav N
      N > 0: prepend N zeros; N < 0: drop the first -N samples
  m2_compare.py compare INPUT.wav REC.wav REF.wav REPORT.json [--expect-latency N]
      REC = pw-record of the node: ch0 = node sink monitor (first input channel),
      ch2/ch3 = node output L/R (ch1 unused). REF = `hrtfctl render` of INPUT (same block/config).
      Maps every recorded row to its input sample via the monitor (robust to
      dropped recorder/source cycles, which are reported), reports: added latency (output vs monitor, found by
      matching against REF), null residual vs REF in dB re REF peak, per-ear level
      difference vs REF and vs plain playback (downmix of INPUT), bit-exact flags.
"""
import json
import struct
import sys

import numpy as np


def read_wav(path):
    b = open(path, "rb").read()
    i, ch, rate, tag = 12, 1, 0, 0
    body = b""
    while i + 8 <= len(b):
        cid = b[i:i + 4]
        sz = struct.unpack("<I", b[i + 4:i + 8])[0]
        if cid == b"fmt ":
            tag, ch, rate = struct.unpack("<HHI", b[i + 8:i + 16])
            bits = struct.unpack("<H", b[i + 22:i + 24])[0]
            if tag == 0xFFFE:
                tag = struct.unpack("<H", b[i + 32:i + 34])[0]
            if tag != 3 or bits != 32:
                raise SystemExit(f"{path}: only 32-bit float WAV supported (tag {tag}, bits {bits})")
        if cid == b"data":
            body = b[i + 8:] if sz in (0, 0xFFFFFFFF) or i + 8 + sz > len(b) else b[i + 8:i + 8 + sz]
            break
        i += 8 + sz + (sz & 1)
    n = len(body) // (4 * ch)
    return np.frombuffer(body[:n * 4 * ch], dtype="<f4").reshape(n, ch).copy(), rate


def write_wav(path, x, rate):
    x = np.asarray(x, dtype="<f4")
    n, ch = x.shape
    data = x.tobytes()
    hdr = b"RIFF" + struct.pack("<I", 4 + 26 + 12 + 8 + len(data)) + b"WAVE"
    fmt = b"fmt " + struct.pack("<IHHIIHHH", 18, 3, ch, rate, rate * ch * 4, ch * 4, 32, 0)
    fact = b"fact" + struct.pack("<II", 4, n)
    open(path, "wb").write(hdr + fmt + fact + b"data" + struct.pack("<I", len(data)) + data)


H = 1 / np.sqrt(2)
DOWNMIX = {  # plain playback (D-016 reference), LFE excluded
    1: [[1, 1]],
    2: [[1, 0], [0, 1]],
    6: [[1, 0], [0, 1], [H, H], [0, 0], [H, 0], [0, H]],
    8: [[1, 0], [0, 1], [H, H], [0, 0], [H, 0], [0, H], [H, 0], [0, H]],
}


def db(x):
    return 20 * np.log10(max(x, 1e-30))


def onset(v):
    nz = np.nonzero(np.abs(v) > 0)[0]
    return int(nz[0]) if len(nz) else None


def map_rows(mon, x0):
    """Recorded row -> input sample index, from the node's monitor channel (= the
    node's input in the same cycle). Anchors = nonzero monitor samples whose value
    occurs once in the input; rows between two anchors are filled in only when the
    anchors are consistent (index step == row step), so dropped/inserted recorder
    or source cycles leave those rows unmapped instead of mis-aligned."""
    vals, first, counts = np.unique(x0, return_index=True, return_counts=True)
    uniq = {float(v): int(i) for v, i, c in zip(vals, first, counts) if c == 1 and v != 0}
    idx = np.full(len(mon), -1, dtype=np.int64)
    anchors = [(r, uniq[float(v)]) for r, v in enumerate(mon) if v != 0 and float(v) in uniq]
    for (r0, i0), (r1, i1) in zip(anchors, anchors[1:]):
        if i1 - i0 == r1 - r0:
            idx[r0:r1 + 1] = np.arange(i0, i1 + 1)
    if anchors:  # leading silence before the first anchor
        r0, i0 = anchors[0]
        k = min(r0, i0)
        idx[r0 - k:r0] = np.arange(i0 - k, i0)
    # a mapped row must show the input sample it claims (zeros included)
    ok = idx >= 0
    ok[ok] = mon[ok] == x0[idx[ok]]
    idx[~ok] = -1
    return idx


def compare(inp, rec, ref, report, expect_latency):
    x, r1 = read_wav(inp)
    y, r2 = read_wav(rec)
    z, r3 = read_wav(ref)
    out = {"input": inp, "rate": r1, "rec_frames": len(y)}
    if not (r1 == r2 == r3):
        out["error"] = f"rate mismatch {r1} {r2} {r3}"
    idx = map_rows(y[:, 0], x[:, 0])
    mapped = idx >= 0
    out["rows_mapped"] = int(mapped.sum())
    # monitor continuity: number of discontinuities (recorder/source drops)
    m = np.nonzero(mapped)[0]
    out["monitor_discontinuities"] = int(np.sum(np.diff(idx[m]) != np.diff(m))) if len(m) > 1 else 0
    out["alignment"] = "monitor-anchors"
    if out["rows_mapped"] < len(x) // 2:
        # Sparse signal (clicks, bursts): too few unique anchors. Fall back to one
        # contiguous alignment on the monitor onset; any drop then shows as a failure.
        xo, mo = onset(x[:, 0]), onset(y[:, 0])
        if xo is not None and mo is not None:
            st = mo - xo
            r = np.arange(len(y))
            idx = np.where((r - st >= 0) & (r - st < len(x)), r - st, -1)
            ok = idx >= 0
            ok[ok] = y[ok, 0] == x[idx[ok], 0]
            out["monitor_mismatch_rows"] = int(np.sum((idx >= 0) & ~ok))
            mapped = idx >= 0
            m = np.nonzero(mapped)[0]
            out["rows_mapped"] = int(mapped.sum())
            out["monitor_discontinuities"] = 0
            out["alignment"] = "onset"
    if out["rows_mapped"] < len(x) // 2:
        out["error"] = "monitor channel could not be aligned with the input"
        out["pass"] = False
        json.dump(out, open(report, "w"), indent=1)
        print(json.dumps(out, indent=1))
        return 1
    zpk = np.max(np.abs(z))
    n_ref = len(z)
    best = None
    for lat in range(0, 4097):
        k = idx - lat
        use = mapped & (k >= 0) & (k < n_ref)
        use &= np.abs(z[np.clip(k, 0, n_ref - 1), 0]) > 0
        rows = np.nonzero(use)[0][:4096]
        if len(rows) < 256:
            continue
        e = np.max(np.abs(y[rows, 2] - z[k[rows], 0]))
        if best is None or e < best[1]:
            best = (lat, e)
        if e == 0:
            break
    lat = best[0]
    out["added_latency_samples"] = lat
    k = idx - lat
    use = mapped & (k >= 0) & (k < n_ref)
    rows = np.nonzero(use)[0]
    out["rows_compared"] = int(len(rows))
    o = y[rows, 2:4].astype(np.float64)
    zz = z[k[rows]].astype(np.float64)
    res = np.max(np.abs(o - zz))
    out["null_residual_db_re_peak"] = round(db(res / zpk), 2) if res > 0 else -400.0
    out["bit_exact_vs_render"] = bool(res == 0)
    # Before the first monitor discontinuity (a source/recorder drop changes what the
    # node received, so later rows legitimately differ from the offline render).
    if out["monitor_discontinuities"] > 0:
        brk = m[np.nonzero(np.diff(idx[m]) != np.diff(m))[0][0]]
        pre = rows < brk
        r0 = np.max(np.abs(o[pre] - zz[pre])) if pre.any() else 0.0
        out["rows_before_first_discontinuity"] = int(pre.sum())
        out["null_before_first_discontinuity_db"] = round(db(r0 / zpk), 2) if r0 > 0 else -400.0
    # Levels over the compared rows, vs render and vs plain playback.
    dm = np.array(DOWNMIX[x.shape[1]], dtype=np.float64)
    plain = x[k[rows]].astype(np.float64) @ dm
    for c, ear in enumerate("LR"):
        p_out = np.mean(o[:, c] ** 2)
        out[f"level_{ear}_vs_render_db"] = round(10 * np.log10(p_out / np.mean(zz[:, c] ** 2)), 4)
        out[f"level_{ear}_vs_plain_db"] = round(10 * np.log10(p_out / np.mean(plain[:, c] ** 2)), 3)
    out["output_peak_dbfs"] = round(db(np.max(np.abs(o))), 2)
    gate = 10 ** (-115 / 20)  # whole-path null gate, D-022
    ok = res / zpk < gate
    if not ok and out["monitor_discontinuities"] > 0:
        # Not a node failure if everything up to the first drop nulls; reported as
        # "pass_until_drop" so harness drops are visible, never hidden.
        out["pass_until_drop"] = bool(out["null_before_first_discontinuity_db"] < -115
                                      and out["rows_before_first_discontinuity"] > 48000)
    if expect_latency is not None:
        ok = ok and lat == expect_latency
    out["pass"] = bool(ok)
    json.dump(out, open(report, "w"), indent=1)
    print(json.dumps(out, indent=1))
    return 0 if ok else (3 if out.get("pass_until_drop") else 1)


def main():
    a = sys.argv[1:]
    if a[:1] == ["pad"]:
        x, r = read_wav(a[1])
        write_wav(a[2], np.concatenate([x, np.zeros((int(float(a[3]) * r), x.shape[1]), np.float32)]), r)
        return 0
    if a[:1] == ["shift"]:  # shift IN OUT N: N > 0 prepend N zeros, N < 0 drop -N samples
        x, r = read_wav(a[1])
        n = int(a[3])
        x = np.concatenate([np.zeros((n, x.shape[1]), np.float32), x]) if n >= 0 else x[-n:]
        write_wav(a[2], x, r)
        return 0
    if a[:1] == ["compare"]:
        exp = None
        if "--expect-latency" in a:
            exp = int(a[a.index("--expect-latency") + 1])
        return compare(a[1], a[2], a[3], a[4], exp)
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main())
