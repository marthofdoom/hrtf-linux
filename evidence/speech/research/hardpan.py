# Onset-weighted low-band dominance (time domain, 800 Hz LP, 2.67 ms chunks). Usage: hardpan.py scenes DIR | kemar REV
import numpy as np, sys, glob, os, math
sys.path.insert(0,'/mnt/gaming/modlists/Projects/hrtf-linux/tools')
from scipy.signal import butter, sosfilt, resample_poly, fftconvolve, lfilter
FS=48000.; N=144000; CH=128; LAGC=8; LAM=float(os.environ.get('LAM','0.8')); dec=np.exp(-CH/(FS*0.5))
GS=[12,14,16,18,20]; GM=10**(-15/20)
sos=butter(4,800/(FS/2),output='sos')
def res(es,ew,c):
    if es>0 and c>0:
        g=min(c/es,GM); return max(ew-2*g*c+g*g*es,1e-12*ew,1e-30)
    return max(ew,1e-30)
def stat(l,r,dl,dr):
    l=sosfilt(sos,l); r=sosfilt(sos,r)
    n=len(l)//CH
    el=(l[:n*CH].reshape(n,CH)**2).sum(1); er=(r[:n*CH].reshape(n,CH)**2).sum(1); ex=(l[:n*CH]*r[:n*CH]).reshape(n,CH).sum(1)
    pd=(dl[:n*CH].reshape(n,CH)**2).sum(1)+(dr[:n*CH].reshape(n,CH)**2).sum(1)
    E=el+er; Em=E.max(); A=np.zeros(4); s=-1; out=np.zeros(len(GS)); tot=0; dmax=-99
    for c in range(LAGC,n):
        if E[c]>=4*E[c-LAGC] and E[c]>1e-5*Em:
            sc=0 if el[c]>=er[c] else 1
            if sc!=s: A[:]=0; s=sc
            es,ew=(el[c],er[c]) if s==0 else (er[c],el[c])
            A=LAM*A+np.array([es,ew,ex[c],1.0])
        else: A*=dec
        if c*CH<28800: continue
        tot+=pd[c]
        if A[3]>=3.0:
            d=10*np.log10(max(A[0],1e-30)/res(A[0],A[1],A[2])); dmax=max(dmax,d)
            out+=pd[c]*(d>=np.array(GS))
    return out/max(tot,1e-30), dmax
if sys.argv[1]=='scenes':
    for p in sorted(glob.glob(sys.argv[2]+'/*.f32')):
        name=os.path.basename(p)[:-4]
        if 'bed' in name: continue
        d=np.fromfile(p,dtype='<f4').reshape(4,N).astype(np.float64)
        o,dm=stat(d[0],d[1],d[2],d[3]); print(f"{name:36s} dmax {dm:5.1f} "+" ".join(f"G{g}:{v:.2f}" for g,v in zip(GS,o)))
else:
    import hrir_tools as h
    hs=h.load_hrir('/mnt/gaming/modlists/Projects/hrtf-linux/data/hrtf/MIT_KEMAR_normal_pinna.hrir')
    src=os.environ.get('SRC','/tmp/hlg/speech/sig/f0_120_Cp_0.f32')
    x=np.fromfile(src,dtype='<f4').reshape(4,N)[0].astype(np.float64)/0.7071
    REV=sys.argv[2]
    def tail(seed,pre_ms):
        r=np.random.default_rng(seed).uniform(-1,1,int(0.7*FS)); t=np.arange(len(r))/FS
        hh=lfilter([0.65],[1,-0.35],r)*np.exp(-6.9*t/0.7)*np.where(t<0.02,2,1)
        hh=np.r_[np.zeros(int(pre_ms*48)),hh]; return hh/np.sqrt((hh**2).sum())
    if REV!='dry': rv=[fftconvolve(x,tail(11,2))[:N],fftconvolve(x,tail(12,2))[:N]]
    res_=[]
    for m in range(len(hs.pos)):
        az,el=hs.pos[m][0],hs.pos[m][1]
        ir=[resample_poly(hs.ir[m][e],160,147) for e in range(2)]
        s=[fftconvolve(x,ir[e])[:N] for e in range(2)]; d=list(s)
        if REV!='dry':
            pd_=s[0]@s[0]+s[1]@s[1]; k=np.sqrt(pd_/(rv[0]@rv[0]+rv[1]@rv[1])*10**(-float(REV)/10)); s=[s[e]+k*rv[e] for e in range(2)]
        o,dm=stat(s[0],s[1],d[0],d[1]); res_.append((dm,o,az,el))
    res_.sort(key=lambda t:-t[0])
    print(f"KEMAR rev {REV}: worst dmax: "+", ".join(f"{t[0]:.1f}@({t[2]:.0f},{t[3]:.0f})" for t in res_[:8]))
    for i,g in enumerate(GS): print(f"  G{g}: max share {max(t[1][i] for t in res_):.3f}")
