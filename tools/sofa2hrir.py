#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""sofa2hrir.py - one-time converter: SOFA (netCDF4/HDF5) -> simple binary HRIR file.

Usage:
    sofa2hrir.py in.sofa out.hrir

Requires h5py + numpy. Only SOFAConventions == "SimpleFreeFieldHRIR" with
DataType == "FIR" is accepted; anything else is an error (no guessing).

Delay handling: Data.Delay must be integer-valued and non-negative. Each IR is
prepended with that many zeros (per measurement/receiver) and all IRs are
zero-padded at the end to the common length N' = N + max_delay, so ITD is
preserved in the IR itself.

Positions are written as (azimuth_deg, elevation_deg, distance_m) in SOFA
convention: azimuth counter-clockwise from front in [0,360) (+90 = left),
elevation up positive. Cartesian SOFA positions are converted.

Receiver order: ReceiverPosition (mandatory for SimpleFreeFieldHRIR) is checked
so that receiver 0 really is the LEFT ear (SOFA: listener faces +x, +y = left).
If receiver 0 is at y < 0 (right ear) the two receivers are swapped in Data.IR
and Data.Delay with a notice on stderr; a missing/ambiguous/unknown
ReceiverPosition (same sign, |y| < 1e-6, sign varying over M) is an error.

Output format (all little-endian):

offset 0: magic 8 bytes b"HRIRF64\\0"
u32 version = 1
u32 M (measurements), u32 R (receivers, =2), u32 N (IR length in samples after delay handling)
f64 sample_rate
u32 name_len, then name_len bytes UTF-8 name = f"{DatabaseName} / {ListenerShortName}" (missing attrs -> empty string parts)
then f64 positions[M][3] (azimuth_deg, elevation_deg, distance_m)
then f64 ir[M][R][N] (receiver 0 = left ear, 1 = right ear)
No padding anywhere.
"""
import argparse
import struct
import sys

import numpy as np

MAGIC = b"HRIRF64\0"
VERSION = 1


def die(msg):
    print(f"sofa2hrir: error: {msg}", file=sys.stderr)
    sys.exit(1)


def receiver_y(recv_pos, rtype, runits, M):
    """Cartesian y (SOFA +y = left) per receiver as an (R, I) array, I in (1, M)."""
    rp = np.asarray(recv_pos, dtype=np.float64)
    if rp.ndim == 2:
        rp = rp[:, :, None]
    if rp.ndim != 3 or rp.shape[1] != 3 or rp.shape[2] not in (1, M):
        die(f"ReceiverPosition shape {np.shape(recv_pos)} incompatible with M={M}")
    parts = [p.strip() for p in runits.split(",")]
    if rtype == "cartesian":
        if not all(p in ("metre", "meter") for p in parts) or len(parts) not in (1, 3):
            die(f'unsupported cartesian ReceiverPosition Units "{runits}"')
        y = rp[:, 1, :]
    elif rtype == "spherical":
        if len(parts) != 3 or parts[0] != "degree" or parts[1] != "degree" \
                or parts[2] not in ("metre", "meter"):
            die(f'unsupported spherical ReceiverPosition Units "{runits}"')
        az, el, r = np.radians(rp[:, 0, :]), np.radians(rp[:, 1, :]), rp[:, 2, :]
        y = r * np.cos(el) * np.sin(az)
    else:
        die(f'unsupported ReceiverPosition Type "{rtype}"')
    if not np.all(np.isfinite(y)):
        die("non-finite ReceiverPosition")
    return y


def receiver_order(recv_pos, rtype, runits, M):
    """True = receivers must be swapped so receiver 0 is the left ear (y > 0).

    Refuses (die) on anything ambiguous; no guessing."""
    y = receiver_y(recv_pos, rtype, runits, M)
    if y.shape[0] != 2:
        die(f"ReceiverPosition has {y.shape[0]} receivers, expected 2")
    if np.any(np.abs(y) < 1e-6):
        die("ReceiverPosition y is ~0 for a receiver (cannot tell left from right)")
    pos = np.all(y > 0, axis=1)
    neg = np.all(y < 0, axis=1)
    if not np.all(pos | neg):
        die("ReceiverPosition y changes sign over measurements")
    if pos[0] and neg[1]:
        return False
    if neg[0] and pos[1]:
        return True
    die("ReceiverPosition y has the same sign for both receivers")


def attr_str(attrs, key, required=False):
    if key not in attrs:
        if required:
            die(f"missing attribute {key}")
        return ""
    v = attrs[key]
    if isinstance(v, np.ndarray):
        if v.size != 1:
            die(f"attribute {key} has {v.size} elements, expected 1")
        v = v.reshape(-1)[0]
    if isinstance(v, (bytes, np.bytes_)):
        return bytes(v).decode("utf-8", errors="strict").rstrip("\0").strip()
    return str(v).rstrip("\0").strip()


def load(path):
    import h5py
    try:
        f = h5py.File(path, "r")
    except Exception as e:  # noqa: BLE001 - report loudly and exit
        die(f"cannot open {path} as HDF5: {e}")
    with f:
        ga = f.attrs
        conv = attr_str(ga, "SOFAConventions", required=True)
        if conv != "SimpleFreeFieldHRIR":
            die(f'SOFAConventions is "{conv}", only "SimpleFreeFieldHRIR" supported')
        dtype = attr_str(ga, "DataType", required=True)
        if dtype != "FIR":
            die(f'DataType is "{dtype}", only "FIR" supported')
        for k in ("Data.IR", "Data.SamplingRate", "Data.Delay", "SourcePosition",
                  "ReceiverPosition"):
            if k not in f:
                die(f"missing dataset {k}")
        ir = np.array(f["Data.IR"], dtype=np.float64)
        sr = np.array(f["Data.SamplingRate"], dtype=np.float64).reshape(-1)
        delay = np.array(f["Data.Delay"], dtype=np.float64)
        pos = np.array(f["SourcePosition"], dtype=np.float64)
        ptype = attr_str(f["SourcePosition"].attrs, "Type", required=True).lower()
        punits = attr_str(f["SourcePosition"].attrs, "Units", required=True).lower()
        rpos = np.array(f["ReceiverPosition"], dtype=np.float64)
        rtype = attr_str(f["ReceiverPosition"].attrs, "Type", required=True).lower()
        runits = attr_str(f["ReceiverPosition"].attrs, "Units", required=True).lower()
        name_db = attr_str(ga, "DatabaseName")
        name_ln = attr_str(ga, "ListenerShortName")
        lic = attr_str(ga, "License")

    if ir.ndim != 3:
        die(f"Data.IR must be 3-D (M x R x N), got shape {ir.shape}")
    M, R, N = ir.shape
    if R != 2:
        die(f"Data.IR has R={R} receivers, only 2 supported")
    if sr.size == 0 or not np.all(sr == sr[0]):
        die(f"Data.SamplingRate has multiple/no distinct values: {np.unique(sr)}")
    sr = float(sr[0])

    # Delay: 1xR, MxR (or flat R / 1 forms of those); broadcast to MxR
    d = delay
    if d.ndim == 1:
        d = d.reshape(1, -1)
    if d.ndim != 2 or d.shape[1] != R or d.shape[0] not in (1, M):
        die(f"Data.Delay shape {delay.shape} incompatible with M={M}, R={R}")
    d = np.broadcast_to(d, (M, R))
    if np.any(np.abs(d - np.round(d)) > 1e-9):
        die("fractional Data.Delay not supported")
    swap = receiver_order(rpos, rtype, runits, M)
    ry = receiver_y(rpos, rtype, runits, M).mean(axis=1)
    if swap:
        print("sofa2hrir: notice: ReceiverPosition says receiver 0 is the RIGHT ear; "
              "swapping so receiver 0 = left", file=sys.stderr)
        ir = ir[:, ::-1, :].copy()
        d = d[:, ::-1]
        ry = ry[::-1]
    di = np.round(d).astype(np.int64)
    if np.any(di < 0):
        die("negative Data.Delay not supported")
    maxd = int(di.max())
    if maxd > 0:
        out = np.zeros((M, R, N + maxd), dtype=np.float64)
        for m in range(M):
            for r in range(R):
                k = int(di[m, r])
                out[m, r, k:k + N] = ir[m, r]
        ir = out
        N = N + maxd

    # Positions
    if pos.ndim != 2 or pos.shape[1] != 3 or pos.shape[0] not in (1, M):
        die(f"SourcePosition shape {pos.shape} incompatible with M={M}")
    pos = np.broadcast_to(pos, (M, 3)).copy()
    if ptype == "spherical":
        parts = [p.strip() for p in punits.split(",")]
        if len(parts) != 3 or parts[0] != "degree" or parts[1] != "degree" \
                or parts[2] not in ("metre", "meter"):
            die(f'unsupported spherical SourcePosition Units "{punits}"')
        az, el, dist = pos[:, 0], pos[:, 1], pos[:, 2]
    elif ptype == "cartesian":
        parts = [p.strip() for p in punits.split(",")]
        if not all(p in ("metre", "meter") for p in parts) or len(parts) not in (1, 3):
            die(f'unsupported cartesian SourcePosition Units "{punits}"')
        x, y, z = pos[:, 0], pos[:, 1], pos[:, 2]
        az = np.degrees(np.arctan2(y, x))
        el = np.degrees(np.arctan2(z, np.hypot(x, y)))
        dist = np.sqrt(x * x + y * y + z * z)
    else:
        die(f'unsupported SourcePosition Type "{ptype}"')
    az = np.mod(az, 360.0)
    positions = np.stack([az, el, dist], axis=1)
    if not np.all(np.isfinite(positions)) or not np.all(np.isfinite(ir)):
        die("non-finite values in positions or IR")

    return dict(M=M, R=R, N=N, sr=sr, name=f"{name_db} / {name_ln}",
                positions=positions, ir=ir, license=lic, swapped=swap, recv_y=ry)


def write(path, d):
    name = d["name"].encode("utf-8")
    with open(path, "wb") as fh:
        fh.write(MAGIC)
        fh.write(struct.pack("<IIII", VERSION, d["M"], d["R"], d["N"]))
        fh.write(struct.pack("<d", d["sr"]))
        fh.write(struct.pack("<I", len(name)))
        fh.write(name)
        fh.write(np.ascontiguousarray(d["positions"]).astype("<f8").tobytes())
        fh.write(np.ascontiguousarray(d["ir"]).astype("<f8").tobytes())


def ang_diff(a, b):
    return np.abs((a - b + 180.0) % 360.0 - 180.0)


def summary(d):
    pos, ir = d["positions"], d["ir"]
    print(f"M = {d['M']}  R = {d['R']}  N = {d['N']}  sample rate = {d['sr']:g} Hz")
    print(f"name = {d['name']!r}")
    ry = d["recv_y"]
    print(f"receivers: 0 = left (y={ry[0]:+.3f} m), 1 = right (y={ry[1]:+.3f} m)"
          + (", swapped from file order" if d["swapped"] else ", file order kept"))
    els, counts = np.unique(np.round(pos[:, 1], 6), return_counts=True)
    print("elevations (deg: count): " + ", ".join(f"{e:g}: {c}" for e, c in zip(els, counts)))
    print(f"distance range = {pos[:, 2].min():g} .. {pos[:, 2].max():g} m")
    print(f"max |ir| = {np.abs(ir).max():.6g}")
    for az0 in (90.0, 270.0):
        # nearest on the sphere to (az0, el=0), approximate by angular distance
        a, e = np.radians(pos[:, 0]), np.radians(pos[:, 1])
        a0 = np.radians(az0)
        cosang = np.cos(e) * np.cos(a - a0)
        m = int(np.argmax(cosang))
        print(f"nearest to az={az0:g}, el=0: index {m} (az={pos[m,0]:g}, el={pos[m,1]:g})")
        pk = np.abs(ir[m]).max()
        for r, nm in enumerate(("left", "right")):
            x = ir[m, r]
            en = 10 * np.log10(np.sum(x * x) + 1e-300)
            idx = np.nonzero(np.abs(x) > 0.1 * pk)[0]
            onset = int(idx[0]) if idx.size else -1
            print(f"  {nm:5s}: energy {en:8.2f} dB, onset index {onset}")
    print(f"License: {d['license']}")


def main():
    ap = argparse.ArgumentParser(description="Convert SimpleFreeFieldHRIR SOFA to simple .hrir binary")
    ap.add_argument("input", help="input .sofa file")
    ap.add_argument("output", help="output .hrir file")
    args = ap.parse_args()
    d = load(args.input)
    write(args.output, d)
    summary(d)


if __name__ == "__main__":
    main()
