# Variants of the onset-weighted non-real share. Usage: qvar.py MODE B  (MODE = scenes DIR | kemar REV)
import numpy as np, sys, glob, os, math
sys.path.insert(0,'/mnt/gaming/modlists/Projects/hrtf-linux/tools')
FS=48000.; N=144000
mode=sys.argv[1]; B=int(sys.argv[2])
QS=np.array([0.1,0.15,0.2])
VAR=[('pw',0.7),('pw',0.85),('fn',0.7),('fn',0.85),('rise',0.7),('rise',0.85)]
def bark(f): return 13*np.arctan(0.00076*f)+3.5*np.arctan((f/7500.)**2)
bins=B+1; df=FS/(2*B); zmax=bark(FS/2); edges=[0]
for i in range(1,8):
    zi=zmax*i/8; k=next((k for k in range(bins) if bark(k*df)>=zi),bins)
    if k>edges[-1] and k<bins: edges.append(k)
edges.append(bins); minb=int(np.ceil(2500*2*B/FS)); kr=[]
for b in range(len(edges)-1):
    lo,hi=edges[b],edges[b+1]
    while hi-lo<minb:
        lo=max(lo-1,0)
        if hi-lo<minb and hi<bins: hi+=1
    kr.append((lo,hi))
klo=int(np.ceil(300/df)); lagb=max(1,int(round(20e-3*FS/B))); dec=np.exp(-B/(FS*0.5))
def frames(s):
    n=len(s)//B; idx=np.arange(2*B)[None,:]+(np.arange(n)[:,None]+1)*B-2*B
    s2=np.r_[np.zeros(2*B),s]; return np.fft.rfft(s2[idx+2*B],axis=1)
def shares(sL,sR,dL=None,dR=None):
    L=frames(sL); R=frames(sR); C=L*np.conj(R); P=abs(L)**2+abs(R)**2
    PD=P if dL is None else abs(frames(dL))**2+abs(frames(dR))**2
    out=np.zeros((len(VAR),len(QS))); tot=0
    for b,(lo,hi) in enumerate(kr):
        lo2=max(lo,klo); p=P[:,lo2:hi].sum(1); re=C[:,lo2:hi].real.sum(1); im=abs(C[:,lo2:hi].imag).sum(1)
        pb=PD[:,edges[b]:edges[b+1]].sum(1)
        acc=np.zeros((len(VAR),3)); pm=p.max()
        for k in range(lagb,len(p)):
            rising=p[k]>=4*p[k-lagb] and p[k]>1e-6*pm
            for v,(kind,lam) in enumerate(VAR):
                if rising:
                    ft=abs(re[k])+im[k]
                    if kind=='pw': w=1.0
                    elif kind=='fn': w=1.0/max(ft,1e-30)
                    else: w=min(p[k]/max(p[k-lagb],1e-30),1e4)/max(ft,1e-30)
                    acc[v]=lam*acc[v]+np.array([w*re[k],w*im[k],1.0])
                else: acc[v]*=dec
            if k*B<28800: continue
            tot+=pb[k]
            for v in range(len(VAR)):
                a=acc[v]; qo=(a[1]+max(-a[0],0))/max(abs(a[0])+a[1],1e-30)
                if a[2]>=2.0: out[v]+=pb[k]*(qo<=QS)
    return out/max(tot,1e-30)
hdr="  ".join(f"{k}{l}" for k,l in VAR)
if mode=='scenes':
    for p in sorted(glob.glob(sys.argv[3]+'/*.f32')):
        name=os.path.basename(p)[:-4]
        if name.startswith('bin') or 'bed' in name: continue
        d=np.fromfile(p,dtype='<f4').reshape(4,N).astype(np.float64)
        o=shares(d[0],d[1],d[2],d[3])
        print(f"{name:36s} "+" | ".join(" ".join(f"{x:.2f}" for x in o[v]) for v in range(len(VAR))))
else:
    import hrir_tools as h
    from scipy.signal import resample_poly, fftconvolve, lfilter
    hs=h.load_hrir('/mnt/gaming/modlists/Projects/hrtf-linux/data/hrtf/MIT_KEMAR_normal_pinna.hrir')
    x=np.fromfile('/tmp/hlg/speech/sig/f0_120_Cp_0.f32',dtype='<f4').reshape(4,N)[0].astype(np.float64)/0.7071
    REV=sys.argv[3]
    def tail(seed,pre_ms):
        r=np.random.default_rng(seed).uniform(-1,1,int(0.7*FS)); t=np.arange(len(r))/FS
        hh=lfilter([0.65],[1,-0.35],r)*np.exp(-6.9*t/0.7)*np.where(t<0.02,2,1)
        hh=np.r_[np.zeros(int(pre_ms*48)),hh]; return hh/np.sqrt((hh**2).sum())
    if REV!='dry': rv=[fftconvolve(x,tail(11,2))[:N],fftconvolve(x,tail(12,2))[:N]]
    lat=lambda az,el: abs(math.degrees(math.asin(math.sin(math.radians(az))*math.cos(math.radians(el)))))
    worst={}
    for m in range(0,len(hs.pos)):
        az,el=hs.pos[m][0],hs.pos[m][1]
        if el>=89 or lat(az,el)<10: continue
        ir=[resample_poly(hs.ir[m][e],160,147) for e in range(2)]
        s=[fftconvolve(x,ir[e])[:N] for e in range(2)]
        if REV!='dry':
            pd_=s[0]@s[0]+s[1]@s[1]; k=np.sqrt(pd_/(rv[0]@rv[0]+rv[1]@rv[1])*10**(-float(REV)/10)); d=[s[0],s[1]]; s=[s[e]+k*rv[e] for e in range(2)]
        else: d=s
        o=shares(s[0],s[1],d[0],d[1])
        bk=(10 if lat(az,el)<20 else 20 if lat(az,el)<45 else 45)
        worst[bk]=np.maximum(worst.get(bk,0),o)
    print(f"B={B} rev {REV} variants: {hdr}  (cols Q {QS})")
    for bk in sorted(worst):
        print(f" lat>={bk}: "+" | ".join(" ".join(f"{x:.2f}" for x in worst[bk][v]) for v in range(len(VAR))))
