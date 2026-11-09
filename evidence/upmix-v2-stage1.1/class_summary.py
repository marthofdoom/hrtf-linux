import json,sys,collections
S=sys.argv[1]
def load(p):
    d=json.load(open(p)); out={}
    for it in d['items']:
        for s in it.get('sources',[]):
            if s['role']=='target': out[(it['id'],s['source'])]=(it['cls'],s)
    return out
def grp(k,cls):
    g={cls}
    if cls=='3_binaural': g.add('3_bin_median' if ('az+0_' in k[0] or 'az+180_' in k[0]) else '3_bin_lateral')
    if cls=='1_pan' and 'cp_lin' in k[0]: g.add('1_cp_lin')
    return g
for B in (64,128,256):
    R={n:load(f'{S}/g11_{n}_{B}/results/upmix_on.json') for n in ('rel','st1','v11')}
    R['byp']=load(f'{S}/g11_byp/results/bypass.json')
    agg=collections.defaultdict(lambda:collections.defaultdict(list))
    for k,(cls,s) in R['v11'].items():
        for g in grp(k,cls):
            for n in R:
                if k in R[n]:
                    agg[g][n+'_gc'].append(R[n][k][1]['err_gc']); agg[g][n+'_fb'].append(float(R[n][k][1].get('fb_flip',0)))
    print(f'== B={B}   class: gc rel / st1 / v11   (FB rel/st1/v11)')
    m=lambda x: sum(x)/max(len(x),1)
    for g in sorted(agg):
        a=agg[g]; print('  %-15s n%3d  %5.1f %5.1f %5.1f | byp %5.1f  (%.2f %.2f %.2f)'%(g,len(a['v11_gc']),m(a['rel_gc']),m(a['st1_gc']),m(a['v11_gc']),m(a['byp_gc']),m(a['rel_fb']),m(a['st1_fb']),m(a['v11_fb'])))
    for k,(cls,s) in sorted(R['v11'].items()):
        if cls=='7_v2':
            print('   %-28s %-6s %5.1f %5.1f %5.1f | byp %5.1f  fb %d %d %d'%(k[0],k[1],*[R[n][k][1]['err_gc'] for n in ('rel','st1','v11','byp')],*[int(R[n][k][1].get('fb_flip',0)) for n in ('rel','st1','v11')]))
