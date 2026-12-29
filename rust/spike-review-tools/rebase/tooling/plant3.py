import sys, re, collections, json
sys.path.insert(0, "/tmp/claude-0/s/013218108222/scratchpad/rv-last")
from plant1h import tok_err
from tools import parse_diff as pd
qs = []
for n in (60, 90, 110, 120, 127, 128, 140, 170, 200, 250):
    qs += ["{a: " * n + "1" + "}" * n, "[" * n + "]" * n, "(" * n + "1" + ")" * n, "x" + ".{a}" * n, "-" * 0 + "not " * n + "x", "x" + ".a" * n, "x" + "!" * n, "1" + "+1" * n, "f(" * n + ")" * n]
py = pd.probe(["python", "-m", "tools.parse_probe"], pd.PYTHON_DIR, qs)
rs = pd.probe([str(pd.RUST_BIN), "parse-probe"], pd.ROOT, qs)
for q, p, r in zip(qs, py, rs):
    same = (p["section"], pd.literal_rule(p["text"]) if p["section"]=="ast" else p["text"]) == (r["section"], r["text"])
    if same: continue
    dep = {"section": "parse error", "text": "expression nested too deeply"}
    print(f"{q[:14]!r} len={len(q)} py={p['section']}:{p['text'].splitlines()[0][:40]!r} rs={r['section']}:{r['text'].splitlines()[0][:40]!r} -> {pd.classify(q,p,r)} | if rust gave bare depth error -> {pd.classify(q,p,dep)}")
