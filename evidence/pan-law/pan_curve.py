import sys, subprocess, numpy as np, scipy.io.wavfile as wv, scipy.signal as sg
sys.path.insert(0,'/mnt/gaming/modlists/Projects/hrtf-linux/tools')
fs=48000
def band(x,lo,hi):
    sos=sg.butter(4,[lo,hi],btype='band',fs=fs,output='sos'); return sg.sosfiltfilt(sos,x,axis=0)
def cues(y):
    y=y[fs//4:]
    def ild(lo,hi):
        b=band(y,lo,hi); return 10*np.log10(np.sum(b[:,0]**2)/np.sum(b[:,1]**2))
    b=band(y,150,1400)
    n=1<<int(np.ceil(np.log2(2*len(b))))
    X=np.fft.rfft(b[:,0],n)*np.conj(np.fft.rfft(b[:,1],n))
    up=8; Xu=np.zeros(n*up//2+1,complex); Xu[:len(X)]=X
    c=np.fft.irfft(Xu,n*up); m=int(0.001*fs*up)
    lags=np.r_[np.arange(0,m+1),np.arange(-m,0)]; cc=np.r_[c[:m+1],c[-m:]]
    itd=-lags[np.argmax(cc)]/(fs*up)*1e6   # + = left leads
    return ild(100,16000),ild(700,3000),ild(3000,16000),itd
def render(ctl,x,name,extra=()):
    wv.write(name+'_in.wav',fs,x.astype(np.float32))
    subprocess.run([ctl,'render','--layout','stereo',*extra,name+'_in.wav',name+'_out.wav'],check=True,capture_output=True)
    return wv.read(name+'_out.wav')[1].astype(float)
def pan_sig(db,seed=1,dur=3.0):
    from hrir_tools import pink_noise
    s=pink_noise(int(dur*fs),fs,np.random.default_rng(seed))
    r=10**(-abs(db)/20) if np.isfinite(db) else 0.0
    gl=1/np.sqrt(1+r*r); gr=r*gl
    if db<0: gl,gr=gr,gl
    return np.stack([gl*s,gr*s],1)
if __name__=='__main__':
    ctl=sys.argv[1]; extra=sys.argv[2:]
    print('pan_dB  az_law   ILDbb  ILD.7-3k ILD>3k  ITDus   lvl_dB')
    for db in (0,1,2,3,4,5,6,8,10,12,15,20,30,np.inf):
        x=pan_sig(db); y=render(ctl,x,'t',extra)
        r=10**(-db/20) if np.isfinite(db) else 0
        phi=np.degrees(np.arctan(r)); az=90*(1-phi/45)
        c=cues(y); lvl=10*np.log10(np.sum(y[fs//4:]**2)/np.sum(x[fs//4:]**2))
        print(f'{db:5.0f}  {az:6.1f}  {c[0]:6.1f}  {c[1]:6.1f}  {c[2]:6.1f}  {c[3]:6.0f}  {lvl:6.2f}')
