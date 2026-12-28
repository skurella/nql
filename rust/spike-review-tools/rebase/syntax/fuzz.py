import sys, json, random, collections
sys.path.insert(0, "/home/user/nql/python/tools")
import parse_diff as pd
TOK = ["x","it","not","and","or","true","false","int","?","?","??","::","::","::?","!","!=",".",".",":","[","]","(",")","{","}",",","=>","|","-","+","1","1.","\"a\"","=","*","f(","x =>","-- c\n",".(",".{","? ?",":: ?","::?"+"?", "list(int)", ".5", "<"]
SP = ["", "", " ", " ", "\n", "\t"]
def gen(rng):
    n = rng.randint(1, 9)
    return "".join(rng.choice(TOK) + rng.choice(SP) for _ in range(n))
def main(seed, count):
    rng = random.Random(seed)
    qs = list({gen(rng) for _ in range(count)})
    py = pd.probe(["uv","run","python","tools/parse_probe.py"], pd.PYTHON_DIR, qs)
    rs = pd.probe([str(pd.RUST_BIN),"parse-probe"], pd.ROOT, qs)
    cats = collections.defaultdict(list); un = []; same = ok = 0
    for q,p,r in zip(qs,py,rs):
        if p["section"]=="ast"==r["section"]: ok+=1
        t = pd.literal_rule(p["text"]) if p["section"]=="ast" else p["text"]
        if p["section"]==r["section"] and t==r["text"]: same+=1; continue
        c = pd.classify(q,p,r)
        (cats[c].append((q,t,r["text"])) if c else un.append((q,t,r["text"])))
    print(len(qs), "same", same, "both ok", ok, "unclassified", len(un))
    json.dump({"cats":cats,"un":un}, open(f"out{seed}.json","w"), ensure_ascii=False)
    for c,e in cats.items(): print(len(e), c)
    for q,t,r in sorted(un, key=lambda e: len(e[0]))[:15]:
        print("UN", json.dumps(q)); print("  py", json.dumps(t.split("\n")[0])); print("  rs", json.dumps(r.split("\n")[0]))
main(int(sys.argv[1]), int(sys.argv[2]))
