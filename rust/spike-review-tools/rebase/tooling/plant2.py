import json, sys
sys.path.insert(0, "/tmp/claude-0/s/013218108222/scratchpad/rv-last")
from plant1h import tok_err
from nql.error_format import format_snippet
from nql.span import Span
from tools import parse_diff as pd, rust_diff as rd, querydiff
from tools.parse_probe import outcome

def real(queries):
    rows = rd.run_python(queries)
    import tempfile, pathlib
    rust = rd.run_rust(queries, pathlib.Path(tempfile.mkdtemp(dir="/tmp/claude-0/s/013218108222/scratchpad/rv-last")))
    secs = rd.parse_sections([q for _, q in queries])
    return rows, [r[2] for r in rust], secs

def perr(msg, q, start, end):
    return f"{msg}\n\n{format_snippet(Span(start, end), q)}"

from concurrent.futures import ProcessPoolExecutor
pool = ProcessPoolExecutor(1, initializer=rd._worker_start)
def show(label, catalog, q, py, flags, rs, parses):
    run = lambda other: pool.submit(rd.guarded, (catalog, other)).result()[2]
    b = rd.bucket(q, py, flags, rs, parses if rd.needs_parses(py, rs) else None, run)
    print(f"* {label}\n    query {q[:90]!r} [{catalog}]\n    python {querydiff.short(py)[:110]}  flags={flags}\n    rust   {querydiff.short(rs)[:110]}\n    => {b}")

def as_parse(rs):
    return {"section": "parse error", "text": rs[1].rstrip("\n")}

deep = "+".join(["1"] * 257)
qs = [("university", "1")]
import json as j
rep = j.load(open(pd.ROOT / "rust/target/querydiff/g3000-n2500-s90417-querydiff/report.json"))
cat = next(it["catalog"] for items in rep.values() for it in items if it["query"] == "sum(customers.orders.total)")
Q = [(cat, "sum(customers.orders.total)"), ("casts", "{not: 99999999999999999999}"), ("casts", deep),
     ("casts", '["\\N{EM DASH}", 99999999999999999999]'), ("casts", "[1, 99999999999999999999]"),
     ("casts", "{not: 1}.not + 9223372036854775807"), ("casts", "{not: 1}.not + 9223372036854775806"),
     ("casts", "{or: big, and: or + 1}"), ("casts", '{true: 1, false: "\\ud800"}')]
rows, rust, secs = real(Q)
R = {q: (c, py, fl, rs, secs[q]) for (c, q, py, fl), rs in zip(rows, rust)}

# A
q = Q[0][1]; c, py, fl, rs, (pp, rp) = R[q]
show("real", c, q, py, fl, rs, (pp, rp))
fab = ["parse", tok_err(q, q.index("orders"), "orders")["text"] + "\n"]
print("   (real rust parse-outcome text ends with newline?)", [r[1][-3:] for r in rust if r[0] == "parse"][:3])
for f in (fab, ["parse", fab[1].rstrip("\n")]):
    show("PLANT: rust rejects the field name `orders` after `.`", c, q, py, fl, f, (pp, as_parse(f)))
# B
q = Q[1][1]; c, py, fl, rs, (pp, rp) = R[q]
show("real", c, q, py, fl, rs, (pp, rp))
ren = pd.with_names_for_keywords(q, pp)
want = rd.with_keywords(rd.expected(pool.submit(rd.guarded, (c, ren.query)).result()[2]), ren.keywords)
fake_ast = {"section": "ast", "text": pd.python_with_names_for_keywords(q, pp)}
show("PLANT: rust runs a literal beyond 64 bits under a keyword name", c, q, py, fl, want, (pp, fake_ast))
# C
q = deep; c, py, fl, rs, (pp, rp) = R[q]
show("real", c, q, py, fl, rs, (pp, rp))
f = ["parse", perr("expression nested too deeply", q, 3, 4) + ("\n" if rs[1].endswith("\n") else "")]
show("PLANT: depth error with another span", c, q, py, fl, f, (pp, as_parse(f)))
# D
q = Q[3][1]; c, py, fl, rs, (pp, rp) = R[q]
show("real", c, q, py, fl, rs, (pp, rp))
s = q.index("9999"); f = ["parse", perr("integer literal out of range", q, s, s + 20) + ("\n" if rs[1].endswith("\n") else "")]
show("PLANT: big-int error where real Rust gives the escape's", c, q, py, fl, f, (pp, as_parse(f)))
# E
q = Q[4][1]; c, py, fl, rs, (pp, rp) = R[q]
show("real", c, q, py, fl, rs, (pp, rp))
show("PLANT: rust error outcome for big literal", c, q, py, fl, ["error", "x"], (pp, {"section": "ast", "text": pp["text"]}))
show("PLANT: rust = python's own outcome for big literal", c, q, py, fl, rd.expected(py), (pp, {"section": "ast", "text": pp["text"]}))
# G
for q in (Q[5][1], Q[6][1], Q[7][1], Q[8][1]):
    c, py, fl, rs, (pp, rp) = R[q]
    show("real", c, q, py, fl, rs, (pp, rp))
    if rs[0] == "ok":
        f = list(rs); f[5] = "-9223372036854775808" if "overflow" in rs[5] else rs[5] + " "
        show("PLANT: value changed", c, q, py, fl, f, (pp, rp))
        f = list(rs); f[1] = f[1].replace("int", "float")
        show("PLANT: type changed", c, q, py, fl, f, (pp, rp))
# H python crash downstream
q = deep; c, py, fl, rs, (pp, rp) = R[q]
show("PLANT: python crash, rust ok", "casts", "1", ["crash", "AssertionError: x"], [], rd.expected(R["{or: big, and: or + 1}"][1]), ({"section":"ast","text":"literal 1 @0:1"}, {"section":"ast","text":"literal 1 @0:1"}))
