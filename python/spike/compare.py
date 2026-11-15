"""All engines on the corpus and the generated set; markdown tables."""

import sys
from collections import Counter
from nql.optimizer import rules_py as R
from nql.optimizer import strategy as S
from nql.optimizer.cascades import optimize_cascades
from nql.optimizer.core import Interner
from nql.optimizer.egraph import depth_weighted, optimize_egraph, tree_size
from nql.optimizer.passes import optimize_normalizing, optimize_passes, optimize_worklist
from nql.optimizer.rules_dsl import RULES
from spike.harness import corpus_queries, run


def strat(s):
    def opt(root):
        out, ctx = S.run(s, root)
        return out, {"attempts": ctx.attempts, "fired": ctx.fired}

    return opt


def cse(root):
    i = Interner()
    return i.import_plan(root), {}


ALL = S.Rules(RULES)
ENGINES = {
    "CSE only (hash-consing)": cse,
    "A1 bottom-up sweeps": lambda r: optimize_passes(r),
    "A2 normalizing constructors": lambda r: optimize_normalizing(r),
    "A3 worklist + rebuild above": lambda r: optimize_worklist(r),
    "B innermost": strat(S.innermost(ALL)),
    "B fixpoint(bottom_up)": strat(S.fixpoint(S.bottom_up(S.try_(ALL)))),
    "B outermost": strat(S.outermost(ALL)),
    "C e-graph, tree size": lambda r: optimize_egraph(r, cost_fn=tree_size),
    "C e-graph, depth-weighted": lambda r: optimize_egraph(r, cost_fn=depth_weighted()),
    "D Cascades, depth-weighted": lambda r: optimize_cascades(r, cost_fn=depth_weighted()),
}
SETS = {"corpus": corpus_queries(), "generated": open("spike/generated.txt").read().splitlines()}


def row(name, rs):
    oc = Counter(r.outcome for r in rs)
    ok = [r for r in rs if r.outcome != "crash"]
    nb = sum(r.nodes_before for r in ok)
    na = sum(r.nodes_after for r in ok)
    wb = sum(r.work_before for r in ok)
    wa = sum(r.work_after for r in ok)
    t = sum(r.seconds for r in ok) * 1000
    same = oc.get("same", 0) + oc.get("error-removed", 0)
    bad = len(rs) - same - oc.get("crash", 0)
    return (
        f"| {name} | {same} | {oc.get('crash', 0)} | {bad} | {100 * (na - nb) / nb:+.1f}% | "
        f"{100 * (wa - wb) / wb:+.1f}% | {t / len(ok):.2f} |"
    )


only = sys.argv[1:]
for set_name, qs in SETS.items():
    print(f"\n### {set_name} ({len(qs)} queries)\n")
    print("| engine | same result | crash | wrong | nodes | work | ms/query |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: |")
    for name, opt in ENGINES.items():
        if only and not any(o in name for o in only):
            continue
        print(row(name, run(opt, qs)), flush=True)
