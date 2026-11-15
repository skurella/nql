"""Hand-written regressions: every query that exposed a bug in this spike."""

from nql.optimizer import rules_py as R
from nql.optimizer import strategy as S
from nql.optimizer.cascades import optimize_cascades
from nql.optimizer.demand import optimize_with_pruning
from nql.optimizer.egraph import depth_weighted, optimize_egraph, tree_size
from nql.optimizer.passes import optimize_normalizing
from nql.optimizer.rules_dsl import RULES
from nql.optimizer.rules_extra import filter_through_group
from spike.harness import run, summarize, failures

qs = open("spike/regressions.txt").read().splitlines()
engines = {
    "A2": optimize_normalizing,
    "A2 + group": lambda r: optimize_normalizing(r, R.ALL_RULES + [filter_through_group]),
    "A2 + prune": optimize_with_pruning,
    "B innermost": lambda r: (S.run(S.innermost(S.Rules(RULES)), r)[0], {}),
    "C tree": lambda r: optimize_egraph(r, cost_fn=tree_size),
    "C depth": lambda r: optimize_egraph(r, cost_fn=depth_weighted()),
    "D depth": lambda r: optimize_cascades(r, cost_fn=depth_weighted()),
}
for name, f in engines.items():
    rs = run(f, qs)
    print(summarize(name, rs))
    out = failures(rs, 5)
    if out:
        print(out)
