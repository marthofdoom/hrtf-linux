import sys, os, json, numpy as np
sys.path.insert(0, '/mnt/gaming/modlists/Projects/hrtf-linux/tools')
import location_eval as le, hrir_tools as ht
mdir = '/tmp/hlg/loc_xf_128/sig'
man, hs, Ts, Tm, src = le.load_setup(mdir, None)
it = [i for i in man['items'] if i['id'] == 'mix_bin120_bin-60_amb'][0]
static = [s for s in it['sources'] if 'traj' not in s]
for tag, p in [('bin', '/tmp/hlg/loc_bin_128'), ('xf', '/tmp/hlg/loc_xf_128')]:
    fs, Y = le.read_wav(f'{p}/renders/upmix_on/{it["id"]}.wav')
    xs = [le.read_wav(os.path.join(mdir, s['dry']))[1] for s in static]
    n0 = min(len(x) for x in xs); xs = [x[:n0] for x in xs]
    for s, (HL, HR, coh) in zip(static, le.transfer_miso(xs, Y[:n0], fs, Ts.feat.n)):
        if s['id'] != 'binB': continue
        D, _ = Ts.distances(Ts.feat.cues(HL, HR))
        o = np.argsort(D)[:4]
        print(tag, [(float(ht.wrap180(hs.az[m])), float(hs.el[m]), round(float(D[m]), 3)) for m in o])
