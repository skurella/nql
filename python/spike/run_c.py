import sys
from nql.optimizer.egraph import optimize_egraph, depth_weighted, tree_size
from spike.harness import corpus_queries, run, summarize, failures
from collections import Counter

n = int(sys.argv[1]) if len(sys.argv) > 1 else 2000
sets = {
    "corpus": corpus_queries(),
    "generated": open("spike/generated.txt").read().splitlines()[:n],
}
configs = {
    "C egraph tree-size": {"cost_fn": tree_size},
    "C egraph depth-weighted": {"cost_fn": depth_weighted()},
}
for set_name, qs in sets.items():
    for name, kw in configs.items():
        rs = run(lambda r: optimize_egraph(r, **kw), qs)
        print(summarize(f"{set_name}: {name}", rs))
        stops = Counter(r.stats.get("stop") for r in rs if r.stats)
        print(
            "   stops:",
            dict(stops),
            " max enodes:",
            max((r.stats.get("enodes", 0) for r in rs if r.stats), default=0),
        )
        f = failures(rs, 3)
        if f:
            print(f[-3000:])
