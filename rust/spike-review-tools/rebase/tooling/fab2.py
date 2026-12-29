import sys
sys.path.insert(0, "/tmp/claude-0/s/013218108222/scratchpad/rv")
import probe
from tools import rust_diff, querydiff
qs = [("casts", "1"), ("casts", "2"), ("casts", "3")]
rows = [(c, q, querydiff.outcome(c, q), []) for c, q in qs]
good = [[c, q, rust_diff.expected(o)] for c, q, o, _ in rows]
for label, rust in [("missing", good[:2]), ("reordered", [good[1], good[0], good[2]]), ("other catalog", [["university", "1", good[0][2]]] + good[1:]),
                    ("short ok", [good[0], good[1], ["casts", "3", good[2][2][:5]]]), ("unknown kind", [good[0], good[1], ["casts", "3", ["weird"]]]),
                    ("rust error", [good[0], good[1], ["casts", "3", ["error", "x"]]]), ("py==rs crash text", good)]:
    try:
        b = rust_diff.compare(rows, rust)
        print(label, "=>", {k: len(v) for k, v in b.items()})
    except Exception as e:
        print(label, "=> raises", type(e).__name__, str(e)[:60])
# Python crash / timeout rows
for py in (["crash", "AssertionError: x"], ["timeout"]):
    for rs in (good[0][2], ["error", "e"], ["crash", "p"], ["timeout"]):
        r = [("casts", "1", py, [])]
        print(py[0], "vs", rs[0], "=>", list(rust_diff.compare(r, [["casts", "1", rs]])))
