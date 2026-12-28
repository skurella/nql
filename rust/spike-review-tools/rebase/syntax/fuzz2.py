import sys, json, random, collections
sys.path.insert(0, "/home/user/nql/python/tools")
import parse_diff as pd
OUT="/tmp/claude-0/s/013218108222/scratchpad/r1/"
ATOMS=["x","it","int","true","1","1.5","\"a\"","not","and","or","f(x)","list(int)","{a: int}","{x}","[x]","(x)","{*}","[]","(x + 1)","f(a: 1)","f(not: x)","{x => x}"]
S=["",""," ","\n"," -- c\n"]
def s(r): return r.choice(S)
def atom(r,d):
    if d>0 and r.random()<0.3: return "("+e(r,d-1)+")"
    return r.choice(ATOMS)
def post(r,d):
    out=atom(r,d)
    for _ in range(r.randint(0,5)):
        k=r.randrange(12)
        sub=lambda: e(r,d-1) if d>0 else r.choice(ATOMS)
        b=r.choice(["","","x =>","x => ","it =>","not =>","and =>"])
        if k==0: out+=s(r)+"?"
        elif k==1: out+=s(r)+"!"
        elif k in(2,3): out+=s(r)+r.choice(["::","::?"])+s(r)+atom(r,d)+"".join(s(r)+"?" for _ in range(r.choice([0,0,1,2])))
        elif k==4: out+=s(r)+"["+b+sub()+"]"
        elif k==5: out+=s(r)+"."+s(r)+r.choice(["a","not","and","true","it","int"])
        elif k==6: out+=".{"+b+r.choice(["a","*","a: "+sub(),sub(),"a, "+sub(), "true: 1", sub()+"::int", sub()+"?"])+"}"
        elif k==7: out+=".("+b+sub()+")"
        elif k==8: out+=s(r)+"??"+s(r)+atom(r,d)
        elif k==9: out+=s(r)+r.choice(["?","::","::?","!"])*r.randint(1,3)
        elif k==10: out+=r.choice(["??","?:","? :",":?","!?","?!","!::","?::","::!","?.a","?[1]","!=","! =","?=","? ?","::?"+"?"])
        else: out+=s(r)+r.choice(["+","-","*","=","<","and","or","|","| x =>","and not","or not","??","- not","= not","+ -"])+" "+atom(r,d)
    return out
def e(r,d):
    k=r.randrange(8)
    if k==0: return "not "+post(r,d)
    if k==1: return "-"+post(r,d)
    if k==2: return "{"+r.choice(["","x => "])+", ".join(post(r,d) for _ in range(r.randint(0,2)))+"}"
    if k==3: return "f("+", ".join([post(r,d) for _ in range(r.randint(0,2))]+[r.choice(["a","it","not","true"])+r.choice([": ",":",": :","::"," ::?"])+post(r,d) for _ in range(r.randint(0,2))])+")"
    return post(r,d)
def main(seed,count):
    r=random.Random(seed)
    qs=set()
    while len(qs)<count:
        q=e(r,r.randint(0,2))
        if r.random()<0.15: q=pd.mutate(r,q)
        qs.add(q)
    qs=list(qs)
    py=pd.probe(["uv","run","python","tools/parse_probe.py"], pd.PYTHON_DIR, qs)
    rs=pd.probe([str(pd.RUST_BIN),"parse-probe"], pd.ROOT, qs)
    cats=collections.defaultdict(list); un=[]; same=ok=0
    for q,p,rr in zip(qs,py,rs):
        if p["section"]=="ast"==rr["section"]: ok+=1
        t=pd.literal_rule(p["text"]) if p["section"]=="ast" else p["text"]
        if p["section"]==rr["section"] and t==rr["text"]: same+=1; continue
        c=pd.classify(q,p,rr)
        (cats[c].append((q,t,rr["text"])) if c else un.append((q,t,rr["text"])))
    print(len(qs),"same",same,"both ok",ok,"unclassified",len(un))
    json.dump({"cats":cats,"un":un},open(OUT+f"f2_{seed}.json","w"),ensure_ascii=False)
    for c,x in cats.items(): print(len(x),c)
    for q,t,rr in sorted(un,key=lambda x:len(x[0]))[:15]:
        print("UN",json.dumps(q)); print("  py",json.dumps(t.split("\n")[0])); print("  rs",json.dumps(rr.split("\n")[0]))
main(int(sys.argv[1]),int(sys.argv[2]))
