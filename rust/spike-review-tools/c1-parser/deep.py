import json, subprocess, sys, itertools, collections
units = [".{a}", "[1]", ".a", ".(a)", "!", ".{a}[1]", ".a[1]", ".(a)[1]", ".{a}!", "[x => 1]", ".{x => a}", ".(x => a)", ".{a}.a", ".{a}.(a)", "!.{a}", ".{*}"]
wraps = ["{x%s}", "{x.{a}%s}", "{x%s, y}", "f(%s)".replace("%s","x%s"), "{a: x%s}", "[x%s]", "x.{y%s}", "x.{y.{b}%s}", "{x.a%s}", "{x.(a)%s}", "{x!%s}", "{x[1]%s}","{it%s}", "{1%s}", "x%s", "f(a: x%s)", "x.(y%s)", "x[y%s]", "{{x%s}}", "{z => x%s}"]
qs = []
for u, w in itertools.product(units, wraps):
    for n in range(120, 131) if len(u)>4 and False else range(250, 259):
        qs.append(w % (u * n))
    for n in (126,127,128,129):
        qs.append(w % (u * n))
# nesting constructs
for n in range(250, 260):
    for o, c in [("{a: ", "}"), ("{", "}"), ("[", "]"), ("f(", ")"), ("x.(", ")"), ("x[", "]"), ("-", ""), ("not ", ""), ("x.{a: ", "}"), ("{x.{", "}}"), ("f(a: ", ")"), ("x | ", ""), ("1 + ", ""), ("x ?? ", ""), ("{x => ", "}"), ("x[y => ", "]"),("(", ")!"), ("x.{", "}"), ("{x.(", ")}")]:
        for leaf in ["x", "1", "{x.{a}}", "x.{a}[1]"]:
            qs.append(o * n + leaf + c * n)
    for sep in ["+", "|", "??", " and ", " or ", "*", "=", "."]:
        qs.append(sep.join(["x"] * n)); qs.append("{" + sep.join(["x"] * n) + "}")
print(len(qs), file=sys.stderr)
inp = "".join(json.dumps(q) + "\n" for q in qs)
r = subprocess.run(["/home/user/nql/rust/target/release/nql", "parse-probe"], input=inp, capture_output=True, text=True)
print("rust rc", r.returncode, r.stderr[-1500:], file=sys.stderr)
rs = [json.loads(l) for l in r.stdout.split("\n") if l.strip()]
print(len(rs), file=sys.stderr)
if "--py" in sys.argv:
    p = subprocess.run(["uv", "run", "python", "tools/parse_probe.py"], input=inp, capture_output=True, text=True, cwd="/home/user/nql/python")
    ps = [json.loads(l) for l in p.stdout.split("\n") if l.strip()]
    print("py", p.returncode, len(ps), p.stderr[-800:], file=sys.stderr)
    sys.path.insert(0, "/home/user/nql/python/tools"); import parse_diff as pd
    c = collections.Counter(); 
    for q, a, b in zip(qs, ps, rs):
        t = pd.literal_rule(a["text"]) if a["section"]=="ast" else a["text"]
        if a["section"]==b["section"] and t==b["text"]: c["same"]+=1; continue
        k=(a["section"], a["text"].strip().split("\n")[0][:50], b["section"], b["text"].strip().split("\n")[0][:60])
        if c[k]<1 : print(k, q[:60], len(q))
        c[k]+=1
    for k,v in c.items(): print(v,k)
else:
    c = collections.Counter((b["section"], b["text"].strip().split("\n")[0][:60]) for b in rs)
    for k,v in c.items(): print(v,k)
