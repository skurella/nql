import json, random, sys, subprocess, re, ast, collections
random.seed(int(sys.argv[1])); N=int(sys.argv[2])
import gen
gen.R.seed(int(sys.argv[1]))
qs=[gen.query() for _ in range(N)]
inp="".join(json.dumps(q)+"\n" for q in qs)
py=subprocess.run(["uv","run","python","tools/parse_probe.py"],cwd="/home/user/nql/python",input=inp,capture_output=True,text=True)
rs=subprocess.run(["/home/user/nql/rust/target/release/nql","parse-probe"],input=inp,capture_output=True,text=True)
pl=[json.loads(l) for l in py.stdout.split("\n") if l.strip()]
rl=[json.loads(l) for l in rs.stdout.split("\n") if l.strip()]
assert len(pl)==len(qs)==len(rl),(len(pl),len(rl),py.stderr[-500:],rs.stderr[-500:])
def conv(t):
    out=[]
    for line in t.split("\n"):
        m=re.match(r"^(\s*literal )(.*)( @\d+:\d+)$",line,re.S)
        if m:
            try: v=ast.literal_eval(m.group(2))
            except Exception: print("BADLIT",repr(line)); out.append(line); continue
            s=("true" if v else "false") if isinstance(v,bool) else json.dumps(v,ensure_ascii=False) if isinstance(v,str) else repr(v)
            line=m.group(1)+s+m.group(3)
        out.append(line)
    return "\n".join(out)
cats=collections.defaultdict(list)
both_ok=0
for q,p,r in zip(qs,pl,rl):
    pt=conv(p["text"]) if p["section"]=="ast" else p["text"]
    if p["section"]=="ast" and r["section"]=="ast": both_ok+=1
    if p["section"]==r["section"] and pt==r["text"]: continue
    def head(d):
        if d["section"]!="parse error": return d["section"]
        h=d["text"].split("\n")[0].strip()
        return re.sub(r" at line \d+, column \d+","",h)
    # known categories
    ph,rh=head(p),head(r)
    if ("\r" in q or "\x0c" in q) and p["section"]==r["section"]=="parse error" and ph==rh and pt.replace("\r  ","\r")==r["text"]: cat="indent-CR"
    elif rh=="unexpected token '=>'" : cat="arrow"
    elif re.match(r"unexpected token '\.\d",rh) and p["section"]=="parse error": cat="dotnum"
    elif re.search(r"(and|or)[a-zA-Z0-9_]",q) : cat="andy?"
    elif re.search(r"(and|or|not|true|false)\s*(--[^\n]*\n\s*)*:",q): cat="kw-colon?"
    elif re.search(r",\s*(--[^\n]*\n\s*)*,",q): cat="commacomma"
    elif "99999999999999999999" in q and (rh.startswith("integer") or p["section"]=="ast"): cat="bigint"
    else: cat=f"{ph} || {rh}"
    cats[cat+" :: "+p["section"]+"/"+r["section"]].append((q,pt,r["text"]))
print("N",N,"both ast",both_ok)
for c,v in sorted(cats.items(),key=lambda kv:-len(kv[1])):
    print("##",len(v),c)
    for q,pt,rt in v[:int(sys.argv[3]) if len(sys.argv)>3 else 2]:
        print("   ",json.dumps(q)); 
        if not c.startswith(("arrow :: parse error/parse","dotnum","indent-CR")): print("      py:",json.dumps(pt[:200])); print("      rs:",json.dumps(rt[:200]))
