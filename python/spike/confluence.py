"""Empirical confluence: normal forms under shuffled rule orders (A2)."""

import random
from collections import Counter
from nql.optimizer import rules_py as R
from nql.optimizer.core import node_count
from nql.optimizer.passes import optimize_normalizing
from spike.harness import canonical_text as format_lqp
from spike.harness import corpus_queries, plan

qs = corpus_queries() + open("spike/generated.txt").read().splitlines()
rng = random.Random(1)
orders = [list(R.ALL_RULES)] + [rng.sample(R.ALL_RULES, len(R.ALL_RULES)) for _ in range(8)]
diverge = 0
examples = []
spread = Counter()
for q in qs:
    root = plan(q)
    forms = {}
    for order in orders:
        out, _ = optimize_normalizing(root, order)
        forms.setdefault(format_lqp(out), node_count(out))
    if len(forms) > 1:
        diverge += 1
        sizes = sorted(forms.values())
        spread[sizes[-1] - sizes[0]] += 1
        if len(examples) < 4:
            examples.append((q, sizes))
print(
    f"{diverge} of {len(qs)} queries reach more than one normal form over {len(orders)} rule orders"
)
print("node-count spread between normal forms:", dict(sorted(spread.items())))
for q, sizes in examples:
    print("  ", sizes, q)
