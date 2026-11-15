from collections import Counter
from nql.optimizer import rules_py as R
from nql.optimizer.passes import VerifyingInterner
from spike.harness import CATALOG, corpus_queries, plan

qs = corpus_queries() + open("spike/generated.txt").read().splitlines()
checked = 0
failures = Counter()
for q in qs:
    mk = VerifyingInterner(CATALOG)
    mk.import_plan(plan(q))
    checked += mk.checked
    failures.update(rule for rule, _ in mk.failures)
print("firings checked:", checked, "failures by rule:", dict(failures))


# Plant a bug to show attribution: drop the totality guard on aggregate_out_of_lift.
def buggy_aggregate_out_of_lift(node, mk):
    from nql.planner import lqp

    match node:
        case lqp.AggregateNode(op=op, operand=lqp.LiftNode(producer=p, donor=d, zip_depth=z)) if (
            R.card(node) == R.card(d)
        ):
            return mk.lift(mk.aggregate(op.name, p, z), d, z)
    return None


buggy = [buggy_aggregate_out_of_lift if r is R.aggregate_out_of_lift else r for r in R.ALL_RULES]
checked = 0
failures = Counter()
examples = {}
for q in qs:
    mk = VerifyingInterner(CATALOG, buggy)
    try:
        mk.import_plan(plan(q))
    except Exception as e:
        failures["(crash)"] += 1
        continue
    checked += mk.checked
    for rule, detail in mk.failures:
        failures[rule] += 1
        examples.setdefault(rule, (q, detail))
print("with planted bug: firings checked:", checked, "failures by rule:", dict(failures))
for rule, (q, detail) in examples.items():
    print(" ", rule, "e.g.", q, "|", detail[:120])
