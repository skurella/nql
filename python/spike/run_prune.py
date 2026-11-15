from nql.optimizer.demand import optimize_with_pruning
from nql.optimizer.passes import optimize_normalizing
from spike.harness import corpus_queries, run, summarize, failures

sets = {"corpus": corpus_queries(), "generated": open("spike/generated.txt").read().splitlines()}
for set_name, qs in sets.items():
    base = run(optimize_normalizing, qs)
    rs = run(optimize_with_pruning, qs)
    print(summarize(f"{set_name}: A2", base))
    print(summarize(f"{set_name}: A2 + prune + A2", rs))
    print(
        "   fields dropped:",
        sum(r.stats.get("dropped_fields", 0) for r in rs),
        "in",
        sum(1 for r in rs if r.stats.get("dropped_fields")),
        "queries",
    )
    f = failures(rs, 3)
    if f:
        print(f[-2000:])
