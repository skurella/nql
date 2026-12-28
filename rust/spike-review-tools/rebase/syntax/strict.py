import sys, json, re, collections
sys.path.insert(0, "/home/user/nql/python/tools")
import parse_diff as pd
qs=pd.generate(int(sys.argv[2]), int(sys.argv[1]))
py=pd.probe(["uv","run","python","tools/parse_probe.py"], pd.PYTHON_DIR, qs)
rs=pd.probe([str(pd.RUST_BIN),"parse-probe"], pd.ROOT, qs)
def offset(q,line,col):
    ls=q.split("\n"); return sum(len(l)+1 for l in ls[:line-1])+col-1
def maxdepth(t): return max((len(l)-len(l.lstrip(" ")))//2 for l in t.split("\n"))+1
odd=collections.defaultdict(list); n=collections.Counter()
for q,p,r in zip(qs,py,rs):
    t=pd.literal_rule(p["text"]) if p["section"]=="ast" else p["text"]
    if p["section"]==r["section"] and t==r["text"]:
        if p["section"]=="ast" and maxdepth(t)>256: odd["both ast but py depth>256"].append((q,t,r))
        continue
    c=pd.classify(q,p,r); n[c]+=1
    if c is None: odd["un"].append((q,t,r)); continue
    if c.startswith("keyword where"):
        R=pd.located(r); P=pd.located(p)
        before=pd.source_before(q,R.line,R.column)
        a = re.search(r",(?:\s|--[^\r\n]*[\r\n])*\Z", before) is not None
        b = P.token==":" and pd.KEYWORD_THEN_SKIPPED.search(pd.source_before(q,P.line,P.column)) is not None and pd.source_before(q,P.line,P.column).rstrip().endswith(R.token)
        if not (a or b): odd[c].append((q,t,r))
        n["kw-name a" if a else "kw-name b"]+=1
    if c.startswith("keyword prefix") and p["section"]=="ast":
        R=pd.located(r); o=offset(q,R.line,R.column)
        if f'"{R.token}" @{o}:{o+len(R.token)}' in t or re.search(rf'"{R.token}" @\d+:{o+len(R.token)}\b',t): odd[c].append((q,t,r))
    if c.startswith("depth") and p["section"]=="ast":
        d=maxdepth(t); n[f"depth py {'>256' if d>256 else '<=256'}"]+=1
        if d<=256: odd[c].append((q,str(d),r))
    if c.startswith("text") and p["section"]=="ast":
        if not re.search(r"\\N|\\u[dD][89a-fA-F]|\\U", q): odd[c].append((q,t,r))
        n["text py ast"]+=1
print(n)
for k,v in odd.items():
    print("ODD",k,len(v))
    for q,t,r in v[:6]: print("  ",json.dumps(q)[:200]); print("     py",json.dumps(t[:120])); print("     rs",json.dumps(r["text"][:120]))
