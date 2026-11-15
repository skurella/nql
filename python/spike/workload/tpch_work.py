"""TPC-H work (summed over all five catalogs) without and with the lift
reassociation rules, per query."""

from nql.optimizer import rules_py as R
from nql.optimizer.core import Interner, strict_equal
from nql.optimizer.passes import optimize_normalizing
from spike import harness as H
from spike.workload.tpch_queries import NESTED, TPCH

H.use_tpch()
NEW = {R.lift_reassociate, R.lift_common_broadcast}
old_rules = [r for r in R.ALL_RULES if r not in NEW]
configs = {
    "builder": lambda r: r,
    "CSE": lambda r: Interner().import_plan(r),
    "A2 without reassociation": lambda r: optimize_normalizing(r, old_rules)[0],
    "A2": lambda r: optimize_normalizing(r)[0],
}
totals = {k: 0 for k in configs}
print("| query | " + " | ".join(configs) + " |")
print("| --- |" + " ---: |" * len(configs))
for name, q, _ in TPCH + NESTED:
    root = H.plan(q)
    base = [H.execute(root, c) for c in H.CATALOGS]
    cells = []
    for k, f in configs.items():
        plan = f(root)
        outs = [H.execute(plan, c) for c in H.CATALOGS]
        assert all(
            x[0] == y[0] and (x[0] != "ok" or strict_equal(x[1], y[1])) for x, y in zip(base, outs)
        ), (name, k)
        w = sum(o[2] for o in outs)
        totals[k] += w
        cells.append(f"{w:,}")
    print(f"| {name} | " + " | ".join(cells) + " |", flush=True)
print("| total | " + " | ".join(f"{v:,}" for v in totals.values()) + " |")
