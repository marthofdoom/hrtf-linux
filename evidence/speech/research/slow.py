# Slow-onset frame statistics: for blocks where a band's power rises >= 6 dB over its value LAG ms before
# (and the block is not a classifier fast onset), the fresh frame's non-real share q_f per range and the
# broadband 300-1000 Hz dominance (in-phase removed).
import numpy as np, sys, glob, os
FS=48000.; N=144000
B=int(sys.argv[2]); LAG=float(sys.argv[3]) if len(sys.argv)>3 else 20.0
def bark(f): return 13*np.arctan(0.00076*f)+3.5*np.arctan((f/7500.)**2)
bins=B+1; df=FS/(2*B)
zmax=bark(FS/2); edges=[0]
for i in range(1,8):
    zi=zmax*i/8
    k=next((k for k in range(bins) if bark(k*df)>=zi),bins)
    if k>edges[-1] and k<bins: edges.append(k)
edges.append(bins)
minb=int(np.ceil(2500*2*B/FS)); kr=[]
for b in range(len(edges)-1):
    lo,hi=edges[b],edges[b+1]
    while hi-lo<minb:
        lo=max(lo-1,0)
        if hi-lo<minb and hi<bins: hi+=1
    kr.append((lo,hi))
klo=int(np.ceil(300/df)); kmu=int(np.ceil(1000/df))
lagb=max(1,int(round(LAG*1e-3*FS/B)))
GM=10**(-15/20)
def frames(x):
    n=len(x)//B; fr=np.zeros((n,2*B))
    for k in range(n):
        s=(k+1)*B; fr[k]=x[s-2*B:s] if s>=2*B else np.r_[np.zeros(2*B-s),x[:s]]
    return np.fft.rfft(fr,axis=1)
def res(es,ew,c):
    if es>0 and c>0:
        g=min(c/es,GM); return max(ew-2*g*c+g*g*es,1e-12*ew,1e-30)
    return max(ew,1e-30)
sel=sys.argv[4] if len(sys.argv)>4 else ''
for p in sorted(glob.glob(sys.argv[1]+'/*.f32')):
    name=os.path.basename(p)[:-4]
    if sel and sel not in name: continue
    d=np.fromfile(p,dtype='<f4').reshape(4,N).astype(np.float64)
    L,R,DL,DR=[frames(d[i]) for i in range(4)]
    PL=abs(L)**2; PR=abs(R)**2; C=L*np.conj(R)
    nk=L.shape[0]
    # broadband classifier-bin power per block for the slow-onset test, per range
    qs=[]; doms=[]; wq=[]
    for b,(lo,hi) in enumerate(kr):
        lo2=max(lo,klo)
        P=(PL[:,lo2:hi]+PR[:,lo2:hi]).sum(1)
        pd=(abs(DL[:,edges[b]:edges[b+1]])**2+abs(DR[:,edges[b]:edges[b+1]])**2).sum(1)
        for k in range(int(0.6*FS/B),nk):
            if P[k]<1e-6*P.max(): continue
            if P[k]>=4*P[k-lagb] and P[k] < 4*max(P[k-1],1e-30):  # slow rise, not a fast onset
                c=C[k,lo2:hi]; ft=abs(c.real.sum())+abs(c.imag).sum()
                q=(abs(c.imag).sum()+max(-c.real.sum(),0))/max(ft,1e-30)
                qs.append(q); wq.append(pd[k])
    lp=(PL[:,klo:kmu].sum(1)); rp=(PR[:,klo:kmu].sum(1)); cx=C[:,klo:kmu].real.sum(1)
    P=lp+rp
    for k in range(int(0.6*FS/B),nk):
        if P[k]<1e-6*P.max(): continue
        if P[k]>=4*P[k-lagb]:
            es,ew=(lp[k],rp[k]) if lp[k]>=rp[k] else (rp[k],lp[k])
            doms.append(10*np.log10(es/res(es,ew,cx[k])))
    qs=np.array(qs); wq=np.array(wq); doms=np.array(doms)
    fq=lambda t: (wq*(qs<=t)).sum()/max(wq.sum(),1e-30)
    print(f"{name:42s} nq {len(qs):4d} q<=.1 {fq(.1):.2f} q<=.2 {fq(.2):.2f} | nd {len(doms):3d} dom med {np.median(doms) if len(doms) else 0:5.1f} p10 {np.percentile(doms,10) if len(doms) else 0:5.1f} max {doms.max() if len(doms) else 0:5.1f}")
