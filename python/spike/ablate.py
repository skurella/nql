from collections import Counter
from nql.optimizer import rules_py as R
from nql.optimizer.passes import optimize_normalizing
from spike.harness import corpus_queries, run

SETS = {"corpus": corpus_queries(), "generated": open("spike/generated.txt").read().splitlines()}
FAMILIES = {"shortcut": R.SHORTCUT, "fold": R.FOLD, "lift": R.LIFT, "restrict": R.RESTRICT}
configs = {"all": R.ALL_RULES}
for fam, rules in FAMILIES.items():
    configs[f"without {fam}"] = [r for r in R.ALL_RULES if r not in rules]
    configs[f"only {fam}"] = list(rules)
print(
    "| rules | corpus nodes | corpus work | generated nodes | generated work | rule firings (generated) |"
)
print("| --- | ---: | ---: | ---: | ---: | --- |")
for name, rules in configs.items():
    cells = []
    fired = Counter()
    for set_name, qs in SETS.items():
        rs = run(lambda r: optimize_normalizing(r, rules), qs)
        assert all(r.outcome in ("same", "error-removed", "error-changed") for r in rs), name
        nb = sum(r.nodes_before for r in rs)
        na = sum(r.nodes_after for r in rs)
        wb = sum(r.work_before for r in rs)
        wa = sum(r.work_after for r in rs)
        cells += [f"{100 * (na - nb) / nb:+.1f}%", f"{100 * (wa - wb) / wb:+.1f}%"]
        if set_name == "generated":
            for r in rs:
                fired.update(r.stats["fired"])
    top = ", ".join(f"{k} {v}" for k, v in fired.most_common(6)) if name == "all" else ""
    print(f"| {name} | " + " | ".join(cells) + f" | {top} |", flush=True)
