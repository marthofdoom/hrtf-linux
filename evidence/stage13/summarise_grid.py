import sys,re,collections
# rows: "B=128 shot   X3d az90: a b c| ... " groups: pre(0,1,2,5) x drr(12,6,0,-6) x bed(-40,-25,-10)
PRE=[0,1,2,5]; DRR=[12,6,0,-6]; BED=[-40,-25,-10]
def load(f):
    d={}
    for l in open(f):
        m=re.match(r'B=(\d+) (\w+)\s+(\w+) az(-?[\d.]+):(.*)',l)
        if not m or m.group(3)=='bin': continue
        b,kind,law,az,rest=m.groups()
        vals=[float(x) for x in re.findall(r'\d\.\d\d',rest)]
        if len(vals)!=48: continue
        i=0
        for p in PRE:
            for r in DRR:
                for bd in BED:
                    d[(int(b),kind,law,float(az),p,r,bd)]=vals[i]; i+=1
    return d
def hard(law,az):
    return law=='X3d' or (law=='Lin' and az>=75) or (law=='Cp' and az>=90)
a=load(sys.argv[1]); b=load(sys.argv[2])
print("hard pans (ILD>=18 dB): per B/kind: cells, mean kept before->after, cells >0.1 before->after; by DRR")
for B in [64,128,256]:
  for kind in ['shot','step','speech']:
    ks=[k for k in a if k[0]==B and k[1]==kind and hard(k[2],k[3])]
    if not ks: continue
    line=f"B={B} {kind:6}: n {len(ks)} mean {sum(a[k] for k in ks)/len(ks):.3f}->{sum(b[k] for k in ks)/len(ks):.3f} >0.1 {sum(a[k]>0.1 for k in ks)}->{sum(b[k]>0.1 for k in ks)} |"
    for r in DRR:
      kr=[k for k in ks if k[5]==r]
      line+=f" DRR{r:+}: {sum(a[k] for k in kr)/len(kr):.2f}->{sum(b[k] for k in kr)/len(kr):.2f} (max {max(b[k] for k in kr):.2f})"
    print(line)
print("non-hard pans: mean before->after")
for B in [64,128,256]:
    ks=[k for k in a if k[0]==B and not hard(k[2],k[3])]
    print(f"B={B}: n {len(ks)} mean {sum(a[k] for k in ks)/len(ks):.3f}->{sum(b[k] for k in ks)/len(ks):.3f}, worse by >0.05: {sum(b[k]>a[k]+0.05 for k in ks)}")
print("regressions > 0.05 (any pan):")
rs=sorted([(b[k]-a[k],k) for k in a if b[k]>a[k]+0.05],reverse=True)
for d,k in rs[:25]: print(f"  {k}: {a[k]:.2f} -> {b[k]:.2f}")
print("count by B/kind:", collections.Counter((k[0],k[1]) for d,k in rs))
