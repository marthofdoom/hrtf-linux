import sys, numpy as np, scipy.signal as sg
sys.path.insert(0,'/mnt/gaming/modlists/Projects/hrtf-linux/tools')
import pan_curve as meas
from hrir_tools import pink_noise
fs=48000
def run(ctl, bed_db, rel_db, lowcut=None, extra=()):
    n=fs*12; rng=np.random.default_rng(3)
    s=pink_noise(n,fs,np.random.default_rng(1)); b=pink_noise(n,fs,np.random.default_rng(2))
    if lowcut: b=sg.sosfilt(sg.butter(4,lowcut,btype='low',fs=fs,output='sos'),b); b*=np.std(s)/np.std(b)
    env=np.zeros(n); starts=np.arange(fs//2,n-fs//2,fs//2)
    for st in starts: env[st:st+int(.15*fs)]=1
    s=s*env*10**(rel_db/20)
    r=10**(-bed_db/20) if np.isfinite(bed_db) else 0; gl=1/np.sqrt(1+r*r); gr=r*gl
    x=np.stack([s/np.sqrt(2)+gl*b, s/np.sqrt(2)+gr*b],1)
    y=meas.render(ctl,x,'bed',extra)[:n]
    out=[]
    for win in (int(.15*fs), 1024):
        N=4096; SL=np.zeros(N//2+1,complex); SR=SL.copy(); SS=np.zeros(N//2+1)
        for st in starts:
            w=np.zeros(N); L=min(win,N); w[:L]=np.hanning(L) if win>1024 else np.r_[np.ones(L-64),np.hanning(128)[64:]]
            # response window extends beyond (HRIR short): take N samples, source windowed
            S=np.fft.rfft(s[st:st+N]*w)
            yl=y[st:st+N,0]*1.0; yr=y[st:st+N,1]*1.0
            wy=np.zeros(N); wy[:min(L+256,N)]=1
            SL+=np.fft.rfft(yl*wy)*np.conj(S); SR+=np.fft.rfft(yr*wy)*np.conj(S); SS+=abs(S)**2
        f=np.fft.rfftfreq(N,1/fs); HL=SL/SS; HR=SR/SS
        def ild(lo,hi):
            m=(f>=lo)&(f<hi); wgt=1/np.maximum(f[m],1)
            return 10*np.log10(np.sum(abs(HL[m])**2*wgt)/np.sum(abs(HR[m])**2*wgt))
        m=(f>300)&(f<1400); ph=np.unwrap(np.angle(HL[m]*np.conj(HR[m])))
        itd=np.polyfit(2*np.pi*f[m],ph,1)[0]*1e6  # + = left lags? sign: phase(L)-phase(R) = -w(tL-tR)
        out.append((ild(700,3000),ild(3000,16000),-itd))
    return out
if __name__=='__main__':
    print('centre burst (0 dB pan) over a pink bed; burst path cues: [whole 150 ms] [first 21 ms]  (ILD .7-3k, ILD >3k dB, ITD us, + = left)')
    for ctl in sys.argv[1:]:
        for bed_db,lc in ((np.inf,None),(15,None),(np.inf,250)):
            for rel in (12,6,0,-6):
                o=run(ctl,bed_db,rel,lc)
                print(f'{ctl[-3:]} bed {bed_db:>4} dB L{" <250Hz" if lc else "":7} burst {rel:+3d} dB re bed: '+'  '.join(f'[{a:5.1f} {b:5.1f} {c:5.0f}]' for a,b,c in o))
