"""Do the sound engines reach the same plan? (format_lqp text, canonical up to alignment names)"""

from collections import Counter
from nql.optimizer import strategy as S
from nql.optimizer.cascades import optimize_cascades
from nql.optimizer.core import node_count, kind_counts
from nql.optimizer.egraph import optimize_egraph, depth_weighted, tree_size
from nql.optimizer.passes import optimize_normalizing
from nql.optimizer.rules_dsl import RULES
from spike.harness import canonical_text as format_lqp
from spike.harness import corpus_queries, plan

qs = corpus_queries() + open("spike/generated.txt").read().splitlines()
engines = {
    "B innermost": lambda r: S.run(S.innermost(S.Rules(RULES)), r)[0],
    "C tree": lambda r: optimize_egraph(r, cost_fn=tree_size)[0],
    "C depth": lambda r: optimize_egraph(r, cost_fn=depth_weighted())[0],
    "D depth": lambda r: optimize_cascades(r, cost_fn=depth_weighted())[0],
}
diff = Counter()
smaller = Counter()
larger = Counter()
ex = {}
for q in qs:
    root = plan(q)
    base = optimize_normalizing(root)[0]
    bt, bn = format_lqp(base), node_count(base)
    for name, f in engines.items():
        out = f(root)
        if format_lqp(out) != bt:
            diff[name] += 1
            n = node_count(out)
            if n < bn:
                smaller[name] += 1
            if n > bn:
                larger[name] += 1
            if name == "C tree" and n < bn and name not in ex:
                ex[name] = (q, format_lqp(base), format_lqp(out))
for name in engines:
    print(
        f"{name}: differs from A2 on {diff[name]} of {len(qs)} (fewer nodes {smaller[name]}, more {larger[name]})"
    )
for name, (q, a, b) in ex.items():
    print("example", name, q)
    print(a)
    print(b)
