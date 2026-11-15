"""Check every rule firing on its own, on every catalog: the matched node and
its replacement evaluate the same (the replacement may fail only where the
original fails). Both rule sets: Python rules through A2, pattern-language
rules through `innermost`."""

from collections import Counter
from nql.optimizer import rules_py as R
from nql.optimizer import strategy as S
from nql.optimizer.core import OptExecutor, strict_equal
from nql.optimizer.passes import NormalizingInterner
from nql.optimizer.rules_dsl import RULES
from spike.harness import CATALOGS, corpus_queries, plan


def outcome(node, cat):
    try:
        return "ok", OptExecutor(cat).execute(node)
    except (AssertionError, ArithmeticError) as e:
        return "error", type(e).__name__


def check(pairs, failures, examples, q):
    n = 0
    for rule, before, after in pairs:
        n += 1
        for cat in CATALOGS:
            (k1, v1), (k2, v2) = outcome(before, cat), outcome(after, cat)
            if k1 == "ok" and (k2 != "ok" or not strict_equal(v1, v2)):
                failures[rule] += 1
                examples.setdefault(rule, (q, f"{v1!r} vs {v2!r}"[:150]))
                break
    return n


class Tracing(NormalizingInterner):
    def __init__(self, rules):
        super().__init__(rules)
        self.stats.keep_trace = True


def verify(qs, py_rules=R.ALL_RULES, label=""):
    failures, examples, checked = Counter(), {}, 0
    for q in qs:
        mk = Tracing(py_rules)
        mk.import_plan(plan(q))
        checked += check(mk.stats.trace, failures, examples, q)
        _, ctx = S.run(S.innermost(S.Rules(RULES)), plan(q), trace=True)
        checked += check([(n, b, a) for n, _, b, a in ctx.trace], failures, examples, q)
    print(f"{label}firings checked: {checked}, failing: {dict(failures)}")
    for rule, (q, d) in examples.items():
        print(f"   {rule}: {q} | {d}")


if __name__ == "__main__":
    qs = corpus_queries() + open("spike/generated.txt").read().splitlines()
    verify(qs)

    # A planted bug: aggregate_out_of_lift without its totality guard.
    from nql.planner import lqp

    def buggy_aggregate_out_of_lift(node, mk):
        match node:
            case lqp.AggregateNode(
                op=op, operand=lqp.LiftNode(producer=p, donor=d, zip_depth=z)
            ) if R.card(node) == R.card(d):
                return mk.lift(mk.aggregate(op.name, p, z), d, z)
        return None

    buggy = [
        buggy_aggregate_out_of_lift if r is R.aggregate_out_of_lift else r for r in R.ALL_RULES
    ]
    verify(qs, buggy, "planted bug: ")
