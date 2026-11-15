"""A rule that needs a sub-derivation: filter through group.

`Filter(GroupBy(x, key), pred)`, where `pred` reads the group rows only
through key fields (and as a lift donor, for its shape), equals
`GroupBy(Filter(x, pred_x), Filter(key, pred_x))`: `pred_x` is `pred`
translated to one value per element of `x`, reading each key field from
the key projection instead of the group row. A group is kept or dropped
whole, so the groups that remain keep their order of first occurrence and
all their elements.

The translation is a recursive function that fails on anything else
reading the group (`value`, the whole row). Unlike the restrict rules it
cannot be split into local rules without a node meaning "this value, per
element of the group's input" with push rules of its own.
"""

from __future__ import annotations

from nql.optimizer.core import Interner, Node, children, walk
from nql.planner import lqp
from nql.types import struct_element


class _Untranslatable(Exception):
    pass


def filter_through_group(node: Node, mk: Interner) -> Node | None:
    match node:
        case lqp.FilterNode(input=lqp.GroupByNode(input=x, key=key) as group, predicate=pred):
            pass
        case _:
            return None
    key_names = {f.name for f in struct_element(key.output_type).fields}
    depends: set[int] = set()
    for n in walk(pred):  # children first
        if n is group or any(id(c) in depends for c in children(n)):
            depends.add(id(n))
    memo: dict[int, Node] = {}

    def shape(n: Node) -> Node:
        """A node of the elements' shape for a donor of the groups' shape."""
        if n is group:
            return x
        return tr(n)

    def tr(n: Node) -> Node:
        if id(n) not in depends:
            return n
        if id(n) in memo:
            return memo[id(n)]
        match n:
            case lqp.FieldAccessNode(producer=p, field_name=f) if p is group:
                if f not in key_names:
                    raise _Untranslatable(f)
                out = mk.field_access(key, f)
            case lqp.LiftNode(producer=p, donor=d, zip_depth=z):
                out = mk.lift(tr(p), shape(d), z)
            case lqp.BinaryExprNode(op=op, left=left, right=right):
                out = mk.binary(op.symbol, tr(left), tr(right))
            case lqp.UnaryExprNode(op=op, operand=operand):
                out = mk.unary(op.symbol, tr(operand))
            case lqp.AggregateNode(op=op, operand=operand) if len(n.output_type.cardinality) >= len(
                group.output_type.cardinality
            ):
                # Folds only axes inside one group row. An aggregate that folds
                # the group axis itself would, translated, fold the elements
                # instead of the groups.
                out = mk.aggregate(op.name, tr(operand), len(n.output_type.cardinality))
            case lqp.FieldAccessNode(producer=p, field_name=f):
                out = mk.field_access(tr(p), f)
            case _:
                raise _Untranslatable(type(n).__name__)
        memo[id(n)] = out
        return out

    try:
        pred_x = tr(pred)
    except (_Untranslatable, AssertionError):
        # AssertionError: a constructor's invariant rejected a translated
        # node (the group axis was not where the translation assumed).
        return None
    if pred_x.output_type.cardinality != x.output_type.cardinality:
        return None
    return mk.group(mk.filter(x, pred_x), mk.filter(key, pred_x))
