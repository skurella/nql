"""Render the rewrite derivation of one query: rule, bindings, before -> after."""

import sys
from nql.optimizer import strategy as S
from nql.optimizer.core import kind, children, node_count
from nql.optimizer.rules_dsl import RULES
from nql.planner import lqp
from nql.planner.lqp_format import format_lqp, TypeFormatter
from spike.harness import plan


def sexp(n, depth=3):
    k = kind(n)
    label = {
        "Literal": lambda: repr(n.value),
        "Scan": lambda: n.key,
        "FieldAccess": lambda: f".{n.field_name}",
        "Lift": lambda: f"lift/{n.zip_depth}",
        "BinaryExpr": lambda: n.op.symbol,
        "UnaryExpr": lambda: n.op.symbol,
        "Aggregate": lambda: n.op.name,
        "Projection": lambda: "{" + ",".join(f for f, _ in n.fields) + "}",
        "Filter": lambda: "filter",
        "OuterFilter": lambda: "outer_filter",
        "GroupBy": lambda: "group",
    }[k]()
    kids = children(n)
    if not kids:
        return label
    if depth == 0:
        return f"({label} …)"
    return f"({label} " + " ".join(sexp(c, depth - 1) for c in kids) + ")"


q = sys.argv[1]
root = plan(q)
tf = TypeFormatter()
print("query:", q)
print(format_lqp(root, type_formatter=tf))
out, ctx = S.run(S.innermost(S.Rules(RULES)), root, trace=True)
for i, (name, env, before, after) in enumerate(ctx.trace):
    shown = {
        k: (sexp(v, 1) if hasattr(v, "output_type") else v)
        for k, v in env.items()
        if k not in ("fs",)
    }
    print(f"{i:2d} {name:<24} {sexp(before)}\n   {'':<24} => {sexp(after)}\n   {'':<24}    {shown}")
print(format_lqp(out, type_formatter=tf))
print("nodes", node_count(root), "->", node_count(out))
