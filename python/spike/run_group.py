from nql.optimizer import rules_py as R
from nql.optimizer.rules_extra import filter_through_group
from nql.optimizer.passes import optimize_normalizing
from spike.harness import corpus_queries, run, summarize, failures

sets = {"corpus": corpus_queries(), "generated": open("spike/generated.txt").read().splitlines()}
rules = R.ALL_RULES + [filter_through_group]
for set_name, qs in sets.items():
    rs = run(lambda r: optimize_normalizing(r, rules), qs)
    print(summarize(f"{set_name}: A2 + filter_through_group", rs))
    print("   fired:", sum(r.stats["fired"].get("filter_through_group", 0) for r in rs if r.stats))
    f = failures(rs, 3)
    if f:
        print(f[-2000:])
