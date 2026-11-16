"""Phase ordering on TPC-H: join recognition before or after the lift
reassociation rules, and choosing between the two plans by a stats-free cost
(each node costs 4 ** depth)."""

from nql.optimizer import rules_py as R
from nql.optimizer.core import strict_equal, walk
from nql.optimizer.passes import optimize_normalizing
from nql.optimizer.rules_join import JOIN
from spike import harness as H
from spike.workload.tpch_queries import NESTED, TPCH

H.use_tpch()
NO_REASSOC = [r for r in R.ALL_RULES if r not in (R.lift_reassociate, R.lift_common_broadcast)]


def cost(root):
    return sum(4 ** len(n.output_type.cardinality) for n in walk(root))


def one_phase(r):
    return optimize_normalizing(r, JOIN + R.ALL_RULES)[0]


def two_phase(r):
    first = optimize_normalizing(r, JOIN + NO_REASSOC)[0]
    return optimize_normalizing(first, JOIN + R.ALL_RULES)[0]


rows = []
tot = {"builder": 0, "one": 0, "two": 0, "chosen": 0, "best": 0}
print(
    "| query | builder | joins with reassociation | joins, then reassociation | chosen by cost | best |"
)
print("| --- | ---: | ---: | ---: | ---: | ---: |")
for name, q, _ in TPCH + NESTED:
    r = H.plan(q)
    base = [H.execute(r, c) for c in H.CATALOGS]
    plans = {"one": one_phase(r), "two": two_phase(r)}
    work = {}
    for k, p in plans.items():
        outs = [H.execute(p, c) for c in H.CATALOGS]
        assert all(
            x[0] == y[0] and (x[0] != "ok" or strict_equal(x[1], y[1])) for x, y in zip(base, outs)
        ), (name, k)
        work[k] = sum(o[2] for o in outs)
    chosen = min(plans, key=lambda k: cost(plans[k]))
    w = {
        "builder": sum(b[2] for b in base),
        "one": work["one"],
        "two": work["two"],
        "chosen": work[chosen],
        "best": min(work.values()),
    }
    for k in tot:
        tot[k] += w[k]
    print(f"| {name} | " + " | ".join(f"{w[k]:,}" for k in tot) + " |", flush=True)
print("| total | " + " | ".join(f"{v:,}" for v in tot.values()) + " |")
