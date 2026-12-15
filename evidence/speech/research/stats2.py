import numpy as np, sys, glob, os
FS=48000.; N=144000
B=int(sys.argv[2]) if len(sys.argv)>2 else 128
def bark(f): return 13*np.arctan(0.00076*f)+3.5*np.arctan((f/7500.)**2)
bins=B+1; df=FS/(2*B)
zmax=bark(FS/2); edges=[0]
for i in range(1,8):
    zi=zmax*i/8
    k=next((k for k in range(bins) if bark(k*df)>=zi),bins)
    if k>edges[-1] and k<bins: edges.append(k)
edges.append(bins)
minb=int(np.ceil(2500*2*B/FS))
kr=[]
for b in range(len(edges)-1):
    lo,hi=edges[b],edges[b+1]
    while hi-lo<minb:
        lo=max(lo-1,0)
        if hi-lo<minb and hi<bins: hi+=1
    kr.append((lo,hi))
klo=int(np.ceil(300/df))
taus=np.arange(-48,49)/FS  # +-1 ms
a=np.exp(-B/(0.1*FS))
def frames(x):
    n=len(x)//B
    fr=np.zeros((n,2*B)); 
    for k in range(n):
        s=(k+1)*B; fr[k]=x[max(0,s-2*B):s] if s>=2*B else np.r_[np.zeros(2*B-s),x[:s]]
    return np.fft.rfft(fr,axis=1)
def analyse(path):
    d=np.fromfile(path,dtype='<f4').reshape(4,N).astype(np.float64)
    L,R,DL,DR=[frames(d[i]) for i in range(4)]
    C=L*np.conj(R); PL=abs(L)**2; PR=abs(R)**2
    nb=len(kr); nk=L.shape[0]
    sC=np.zeros(bins,complex); sL=np.zeros(bins); sR=np.zeros(bins)
    out=[]
    w=np.arange(bins)*2*np.pi*df
    E=np.exp(1j*np.outer(taus,w))  # tau x bins
    for k in range(nk):
        sC=a*sC+(1-a)*C[k]; sL=a*sL+(1-a)*PL[k]; sR=a*sR+(1-a)*PR[k]
        if k*B<28800: continue
        for b,(lo,hi) in enumerate(kr):
            lo2=max(lo,klo)
            c=sC[lo2:hi]; 
            pd=(abs(DL[k,edges[b]:edges[b+1]])**2+abs(DR[k,edges[b]:edges[b+1]])**2).sum()
            ac=abs(c).sum()
            if ac<=0: continue
            n=np.sqrt(sL[lo2:hi]*sR[lo2:hi]);
            ok=n>1e-3*n.max()
            ph=np.where(ok, c/np.maximum(abs(c),1e-30),0)
            u1=ok*1.0; u2=np.sqrt(n)*ok; u3=abs(c)/np.maximum(n,1e-30)*ok
            v1=E[:,lo2:hi]@(ph*u1); v2=E[:,lo2:hi]@(ph*u2); v3=E[:,lo2:hi]@(ph*u3)
            dre=v1.real.max()/u1.sum(); dab=v2.real.max()/u2.sum(); t=taus[np.argmax(v3.real)]
            d3=v3.real.max()/u3.sum(); d30=v3.real[48]/u3.sum()
            
            coh=ac/ n.sum()
            q=abs(c.imag).sum()/ac
            # level-ratio flatness: std of per-bin 10log(PL/PR) power weighted
            ild=10*np.log10((sL[lo2:hi]+1e-30)/(sR[lo2:hi]+1e-30)); wt=n/n.sum()
            ilds=np.sqrt((wt*(ild-(wt*ild).sum())**2).sum())
            out.append((b,pd,dre,dab,t,coh,q,ilds,d3,d30))
    return np.array(out)
res={}
for p in sorted(glob.glob(sys.argv[1]+'/*.f32')):
    o=analyse(p)
    name=os.path.basename(p)[:-4]
    if o.ndim<2: continue
    pdw=o[:,1]/o[:,1].sum()
    m=lambda i: (pdw*o[:,i]).sum()
    print(f"{name:45s} u1 {m(2):.2f} u2 {m(3):.2f} u3 {m(8):.2f} u3tau0 {m(9):.2f} coh {m(5):.2f} q {m(6):.2f} tau_us {1e6*m(4):.0f}")
