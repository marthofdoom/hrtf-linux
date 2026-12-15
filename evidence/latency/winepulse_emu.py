#!/usr/bin/env python3
"""Emulate winepulse.drv (wine master, dlls/winepulse.drv/pulse.c) buffer negotiation with libpulse.

1. probe: minreq = fragsize = 1 frame, tlength = maxlength = -1, prebuf 0, CORKED|FIX_RATE|FIX_CHANNELS|EARLY_REQUESTS
   -> def_period = 10 * minreq (pulse_probe_settings), then mmdevapi clamps to >= 10 ms (client.c get_periods).
2. shared-mode IAudioClient::Initialize forces def_period; duration >= 3 * period.
3. connect: minreq = period_bytes, tlength = 3 * period_bytes, maxlength = bufsize, prebuf = 1 frame,
   START_CORKED|START_UNMUTED|ADJUST_LATENCY|VARIABLE_RATE.
Then plays silence for HOLD seconds (so pw-dump can read the node), printing pa_stream_get_latency.
usage: winepulse_emu.py [DURATION_MS] [HOLD_S]
"""
import ctypes as C, sys, time, os

pa = C.CDLL("libpulse.so.0")
class SS(C.Structure):
    _fields_ = [("format", C.c_int), ("rate", C.c_uint32), ("channels", C.c_uint8)]
class ATTR(C.Structure):
    _fields_ = [("maxlength", C.c_uint32), ("tlength", C.c_uint32), ("prebuf", C.c_uint32),
                ("minreq", C.c_uint32), ("fragsize", C.c_uint32)]
for f, r, a in [("pa_mainloop_new", C.c_void_p, []), ("pa_mainloop_get_api", C.c_void_p, [C.c_void_p]),
                ("pa_context_new", C.c_void_p, [C.c_void_p, C.c_char_p]),
                ("pa_context_connect", C.c_int, [C.c_void_p, C.c_char_p, C.c_int, C.c_void_p]),
                ("pa_context_get_state", C.c_int, [C.c_void_p]),
                ("pa_mainloop_iterate", C.c_int, [C.c_void_p, C.c_int, C.c_void_p]),
                ("pa_stream_new", C.c_void_p, [C.c_void_p, C.c_char_p, C.POINTER(SS), C.c_void_p]),
                ("pa_stream_connect_playback", C.c_int, [C.c_void_p, C.c_char_p, C.POINTER(ATTR), C.c_int, C.c_void_p, C.c_void_p]),
                ("pa_stream_get_state", C.c_int, [C.c_void_p]),
                ("pa_stream_get_buffer_attr", C.POINTER(ATTR), [C.c_void_p]),
                ("pa_stream_disconnect", C.c_int, [C.c_void_p]),
                ("pa_stream_cork", C.c_void_p, [C.c_void_p, C.c_int, C.c_void_p, C.c_void_p]),
                ("pa_stream_writable_size", C.c_size_t, [C.c_void_p]),
                ("pa_stream_write", C.c_int, [C.c_void_p, C.c_void_p, C.c_size_t, C.c_void_p, C.c_int64, C.c_int]),
                ("pa_stream_get_latency", C.c_int, [C.c_void_p, C.POINTER(C.c_uint64), C.POINTER(C.c_int)]),
                ("pa_stream_update_timing_info", C.c_void_p, [C.c_void_p, C.c_void_p, C.c_void_p])]:
    getattr(pa, f).restype = r
    getattr(pa, f).argtypes = a

CORKED, ADJ, FIXR, FIXC, VAR, UNMUTED, EARLY = 0x1, 0x2000, 0x80, 0x100, 0x400, 0x10000, 0x4000
F32LE, RATE, CH = 5, 48000, 2
FRAME = 4 * CH
ml = pa.pa_mainloop_new()
ctx = pa.pa_context_new(pa.pa_mainloop_get_api(ml), b"wine-emu")
pa.pa_context_connect(ctx, None, 0, None)
while pa.pa_context_get_state(ctx) not in (4, 5, 6):
    pa.pa_mainloop_iterate(ml, 1, None)
assert pa.pa_context_get_state(ctx) == 4, "context failed"

def connect(attr, flags, name):
    ss = SS(F32LE, RATE, CH)
    s = pa.pa_stream_new(ctx, name, C.byref(ss), None)
    assert pa.pa_stream_connect_playback(s, None, C.byref(attr), flags, None, None) >= 0
    while pa.pa_stream_get_state(s) == 1:
        pa.pa_mainloop_iterate(ml, 1, None)
    assert pa.pa_stream_get_state(s) == 2, "stream failed"
    a = pa.pa_stream_get_buffer_attr(s).contents
    return s, ATTR(a.maxlength, a.tlength, a.prebuf, a.minreq, a.fragsize)

def ms(b):
    return b / FRAME / RATE * 1e3

env = os.environ.get("PULSE_LATENCY_MSEC")
probe, a = connect(ATTR(0xFFFFFFFF, 0xFFFFFFFF, 0, FRAME, FRAME), CORKED | FIXR | FIXC | EARLY, b"format test stream")
print(f"PULSE_LATENCY_MSEC={env}")
print(f"probe: minreq {a.minreq // FRAME} fr ({ms(a.minreq):.2f} ms) tlength {a.tlength // FRAME} fr")
pa.pa_stream_disconnect(probe)
def_period_ms = max(10.0, 10 * ms(a.minreq))
print(f"winepulse def_period = 10*minreq = {10 * ms(a.minreq):.2f} ms -> mmdevapi clamp >=10 ms -> period {def_period_ms:.2f} ms")
dur_ms = max(float(sys.argv[1]) if len(sys.argv) > 1 else 0.0, 3 * def_period_ms)
pfr = round(def_period_ms * RATE / 1000)
pb = pfr * FRAME
bufsize = round(dur_ms * RATE / 1000) * FRAME
s, a = connect(ATTR(bufsize, 3 * pb, FRAME, pb, pb), CORKED | UNMUTED | ADJ | VAR, b"audio stream #1")
print(f"requested: minreq {pfr} fr tlength {3 * pfr} fr maxlength {bufsize // FRAME} fr (duration {dur_ms:.1f} ms)")
print(f"granted:   minreq {a.minreq // FRAME} fr ({ms(a.minreq):.2f} ms) tlength {a.tlength // FRAME} fr ({ms(a.tlength):.2f} ms) "
      f"prebuf {a.prebuf // FRAME} maxlength {a.maxlength // FRAME}")

# ---- faithful winepulse render model (pulse.c pulse_timer_loop / pulse_release_buffer / pulse_write)
UNDER = [0]
CB = C.CFUNCTYPE(None, C.c_void_p, C.c_void_p)
def _uf(st, ud): UNDER[0] += 1
ufcb = CB(_uf)
pa.pa_stream_set_underflow_callback.argtypes = [C.c_void_p, CB, C.c_void_p]
pa.pa_stream_set_underflow_callback(s, ufcb, None)
MODE = os.environ.get("GAME", "full")      # full: game tops its buffer up to `duration`; two: keeps 2 periods
real = bufsize * 2                           # real_bufsize_bytes = bufsize_frames * 2 * frame
held = pa_held = 0                           # held_bytes (virtual padding), pa_held_bytes (not yet in PA)
silence = C.create_string_buffer(1 << 21)
def pwrite():
    global pa_held
    w = pa.pa_stream_writable_size(s)
    n = min(pa_held, w)
    if n:
        pa.pa_stream_write(s, silence, n, None, 0, 0)
        pa_held -= n
def game():
    global held, pa_held
    target = bufsize if MODE == "full" else min(bufsize, 2 * pb)
    n = (target - held) // FRAME * FRAME
    if n > 0:
        held += n; pa_held += n
        if pa_held > real: pa_held = real   # wine drops oldest
        pwrite()
pa.pa_stream_cork(s, 0, None, None)
game()
hold = float(sys.argv[2]) if len(sys.argv) > 2 else 3.0
per = def_period_ms / 1000
t0 = time.time(); nxt = t0 + per; just_started = True
lats = []
while time.time() - t0 < hold:
    while time.time() < nxt:
        pa.pa_mainloop_iterate(ml, 0, None); time.sleep(0.0005)
    nxt += per
    if just_started:
        just_started = False        # 'let it play out a period' (one tick without advancing)
    else:
        pwrite()
        held -= min(pb, held)
    game()                          # event -> game refills
    for _ in range(3): pa.pa_mainloop_iterate(ml, 0, None)
    pa.pa_stream_update_timing_info(s, None, None)
    for _ in range(3): pa.pa_mainloop_iterate(ml, 0, None)
    lat, neg = C.c_uint64(), C.c_int()
    if pa.pa_stream_get_latency(s, C.byref(lat), C.byref(neg)) == 0 and time.time() - t0 > 1:
        lats.append(lat.value / 1000 + ms(pa_held))   # newest sample: local (not yet sent) + PA buffer + sink
if lats:
    lats.sort()
    print(f"[{MODE}] write->sink-out latency p50 {lats[len(lats)//2]:.1f} ms min {lats[0]:.1f} max {lats[-1]:.1f}; "
          f"PA underflows {UNDER[0]} in {hold:.0f} s")
