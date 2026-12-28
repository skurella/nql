import sys, json, re
q=sys.argv[1]; lim=int(sys.argv[2])
items=[json.loads(l) for l in open(q) if l.strip()]
py=[json.loads(l) for l in open(q+'.py.out')]
ruled=[json.loads(l) for l in open(q+'.py.ruled')]
rs=[json.loads(l) for l in open(q+'.rs.out')]
assert len(items)==len(py)==len(rs)==len(ruled),(len(items),len(py),len(rs),len(ruled))
def split(t):
    m=re.search(r'\n(result|execution error|execution panic):', t)
    return (t[:m.start()], t[m.start():]) if m else (t,'')
n={'plan':0,'result':0,'spans':0,'types':0}; shown=dict.fromkeys(n,0)
def show(k,it,a,b):
    if shown[k]>=lim: return
    shown[k]+=1
    print('=== DIFF',k,json.dumps(it)[:700])
    if isinstance(a,str):
        al=a.split('\n'); bl=b.split('\n')
        for x,y in zip(al,bl):
            if x!=y: print('  py:',x[:400]); print('  rs:',y[:400]); break
        else: print('  len differs',len(al),len(bl),al[-2:],bl[-2:])
    else: print('  py:',str(a)[:700]); print('  rs:',str(b)[:700])
for it,p,pr,r in zip(items,py,ruled,rs):
    bigint = re.search(r'\d{19,}|big', it[1]) is not None
    if p['text'].startswith(('EXC','TIMEOUT')) or r['text'].startswith('PANIC') or 'panic:' in r['text']:
        n['plan']+=1; show('plan',it,p['text'][:300],r['text'][-300:]); continue
    pa,pb=split(pr); ra,rb=split(r['text'])
    if pa!=ra: n['plan']+=1; show('plan',it,pa,ra)
    elif pb!=rb and not bigint: n['result']+=1; show('result',it,pb,rb)
    if 'parse error' in r['text'] and bigint: continue
    for k in ('spans','types'):
        a=json.loads(json.dumps(p[k])); b=r[k]
        if a!=b: n[k]+=1; show(k,it,a,b)
print(len(items),'queries; diffs',n)
