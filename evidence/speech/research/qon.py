import numpy as np, sys, glob, os
FS=48000.; N=144000
B=int(sys.argv[2]); LAG=20.0; LAM=float(sys.argv[3]); TAU=0.5
QS=[0.1,0.15,0.2,0.25,0.3]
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
klo=int(np.ceil(300/df)); lagb=max(1,int(round(LAG*1e-3*FS/B))); dec=np.exp(-B/(FS*TAU))
def frames(s):
    n=len(s)//B; idx=np.arange(2*B)[None,:]+(np.arange(n)[:,None]+1)*B-2*B
    s2=np.r_[np.zeros(2*B),s]; return np.fft.rfft(s2[idx+2*B],axis=1)
def run(path):
    d=np.fromfile(path,dtype='<f4').reshape(4,N).astype(np.float64)
    L,R,DL,DR=[frames(d[i]) for i in range(4)]
    C=L*np.conj(R); P=abs(L)**2+abs(R)**2
    tot=0; ov=np.zeros(len(QS))
    for b,(lo,hi) in enumerate(kr):
        lo2=max(lo,klo)
        p=P[:,lo2:hi].sum(1); re=C[:,lo2:hi].real.sum(1); im=abs(C[:,lo2:hi].imag).sum(1)
        pd=(abs(DL[:,edges[b]:edges[b+1]])**2+abs(DR[:,edges[b]:edges[b+1]])**2).sum(1)
        are=aim=an=0.0
        for k in range(lagb,len(p)):
            if p[k]>=4*p[k-lagb] and p[k]>1e-6*p.max():
                are=LAM*are+re[k]; aim=LAM*aim+im[k]; an=LAM*an+1
            else:
                are*=dec; aim*=dec; an*=dec
            if k*B<28800: continue
            tot+=pd[k]
            qo=(aim+max(-are,0))/max(abs(are)+aim,1e-30)
            if an>=2.0:
                ov+=pd[k]*(qo<=np.array(QS))
    return ov/max(tot,1e-30)
sel=sys.argv[4] if len(sys.argv)>4 else ''
for p in sorted(glob.glob(sys.argv[1]+'/*.f32')):
    name=os.path.basename(p)[:-4]
    if sel and sel not in name: continue
    o=run(p); print(f"{name:42s} "+" ".join(f"q{q}:{v:.2f}" for q,v in zip(QS,o)))
