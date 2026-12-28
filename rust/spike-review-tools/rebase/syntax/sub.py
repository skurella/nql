import sys, json, re
sys.path.insert(0, "/home/user/nql/python/tools")
import parse_diff as pd
d=json.load(open(sys.argv[1]))
ents=[x for x in d["cats"].get("keyword before ':' (decision 3)",[])]
KW=re.compile(r"(?<![\w.])(and|or|not|true|false)(?=(?:\s|--[^\r\n]*)*:(?!:))")
M={"and":"anx","or":"ox","not":"nxt","true":"trux","false":"falsx"}
qs=[KW.sub(lambda m:M[m.group(1)],q) for q,_,_ in ents]
py=pd.probe(["uv","run","python","tools/parse_probe.py"], pd.PYTHON_DIR, qs)
rs=pd.probe([str(pd.RUST_BIN),"parse-probe"], pd.ROOT, qs)
def norm(t):
    for k,v in M.items(): t=t.replace('"%s"'%k,'"%s"'%v)
    return t
bad=0; n_ast=0
for (q,_,r0),q2,p,r in zip(ents,qs,py,rs):
    t=pd.literal_rule(p["text"]) if p["section"]=="ast" else p["text"]
    a=norm(t).split("\n")[0] if p["section"]!="ast" else norm(t)
    b=norm(r0).split("\n")[0] if p["section"]!="ast" else norm(r0)
    if p["section"]=="ast": n_ast+=1
    # message compare modulo token text
    a2=re.sub(r"'(anx|ox|nxt|trux|falsx)'","K",a); b2=re.sub(r"'(and|or|not|true|false|anx|ox|nxt|trux|falsx)'","K",b)
    if a2!=b2:
        bad+=1
        if bad<=12: print(json.dumps(q)); print("  pysub",json.dumps(a[:150])); print("  rs   ",json.dumps(b[:150]))
print(len(ents),"ast",n_ast,"bad",bad)
