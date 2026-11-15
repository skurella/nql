import sys
from collections import Counter
from nql.optimizer.cascades import optimize_cascades
from nql.optimizer.egraph import optimize_egraph, depth_weighted
from spike.harness import corpus_queries, run, summarize, failures

n = int(sys.argv[1]) if len(sys.argv) > 1 else 2000
sets = {
    "corpus": corpus_queries(),
    "generated": open("spike/generated.txt").read().splitlines()[:n],
}
configs = {
    "C egraph": lambda r: optimize_egraph(r, cost_fn=depth_weighted()),
    "D cascades": lambda r: optimize_cascades(r, cost_fn=depth_weighted()),
}
for set_name, qs in sets.items():
    for name, opt in configs.items():
        rs = run(opt, qs)
        print(summarize(f"{set_name}: {name}", rs))
        keys = ["attempts", "rule_applications", "matches", "enodes"]
        tot = {k: sum(r.stats.get(k, 0) for r in rs if r.stats) for k in keys}
        print("   ", {k: v for k, v in tot.items() if v})
        f = failures(rs, 2)
        if f:
            print(f[-2500:])
