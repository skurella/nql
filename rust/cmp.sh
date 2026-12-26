nq=/var/tmp/review/nq
R=$1; $nq 'it.commits.(c => c.changes.({s: c.sha, st: status, p: path, o: old_path, a: added, d: deleted}))' $R -t ndjson 2>&1 | head -c 100000 > /tmp/claude-0/ch.json; /var/tmp/pyv/bin/python -I - $R <<'P'
import json,subprocess,sys
R=sys.argv[1]
mine={}
raw=open('/tmp/claude-0/ch.json').read()
for l in raw.splitlines():
    try: v=json.loads(l)
    except Exception: print('bad',l[:300]); break
    for x in (v if isinstance(v,list) else [v]): mine.setdefault(x['s'],[]).append((x['st'][0].upper(),x['o'],x['p'],x['a'],x['d']))
n=0
for sha in subprocess.run(['git','-C',R,'log','--format=%H'],capture_output=True,text=True).stdout.split():
    st=subprocess.run(['git','-C',R,'-c','core.quotepath=false','diff-tree','-r','-M','--root','--no-commit-id','-m','--first-parent','--name-status','-z',sha],capture_output=True).stdout.decode('utf8','replace').split('\0')
    it=iter(st[:-1]); g=[]
    for s in it:
        if s[0]=='R': o=next(it); g.append(('R',o,next(it)))
        else: g.append((s[0],None,next(it)))
    ns=subprocess.run(['git','-C',R,'diff-tree','-r','-M','--root','--no-commit-id','-m','--first-parent','--numstat','-z',sha],capture_output=True).stdout.decode('utf8','replace')
    m=sorted(mine.get(sha,[]),key=lambda x:x[2]); g.sort(key=lambda x:x[2]); n+=1
    counts={}
    it=iter(ns.split('\0')[:-1])
    for s in it:
        a,d,p=s.split('\t',2)
        if p=='': next(it); p=next(it)
        counts[p]=(None if a=='-' else int(a), None if d=='-' else int(d))
    full=[(a,b,c)+counts.get(c,(0,0)) for a,b,c in g]
    if [tuple(x) for x in m]!=full: print(sha[:8],'nq',m,'\n   git',full)
print(n,'commits compared')
P
