import sys, json, re, collections
c=collections.Counter()
for f in sys.argv[1:]:
    for l in open(f):
        t=json.loads(l)['text']
        m=re.search(r'\n(annotation error|unsupported|parse error|execution error|result|panic):\n  (.*)', t)
        if not m: c['??'+t[:50]]+=1; continue
        k=m.group(1)
        msg = m.group(2) if k in('annotation error','unsupported') else ''
        msg=re.sub(r"'[^']*'", "'_'", msg)
        c[(k,msg)]+=1
for k,v in sorted(c.items(), key=lambda kv:-kv[1]): print(v,k)
