"""Equi-join recognition: a correlated equality filter evaluated by lookup.

`inner[k = outer_k]` inside a projection over `outer` normalizes to
`Filter(Lift(inner, d, 0), Lift(ki, d, 0) = Lift(ko, x, len(d)))`: the inner
table repeated for every outer row, and the key compared for every pair.
`LookupNode` indexes the key once. Three rules:

- `split_key_conjunction`: a filter by `eq and rest`, where `eq` is such a
  key equality, is a filter by `eq` followed by a filter by `rest`
  restricted to the rows `eq` keeps.
- `semi_join`: `any(c)` with a key equality among c's conjuncts is `any` of c
  restricted to the rows the equality keeps.
- `lookup_by_key`: a filter, at its first own axis, of a lifted inner value
  by a key equality is a lookup.

Not in the default rules: an experiment measuring what a join node buys.
"""

from __future__ import annotations

from nql.optimizer.core import Interner, Node, OuterFilterNode
from nql.optimizer.rules_py import card
from nql.planner import lqp
from nql.types import FloatType


def peel(node: Node) -> tuple[Node, list[Node]]:
    """`node` as a chain of zip-0 lifts over a base: (base, donors outermost
    first). Lift(Lift(x, a, 0), b, 0) is x repeated over a's rows, then over
    b's: (x, [b, a]). The reassociation rules produce such chains."""
    donors: list[Node] = []
    while isinstance(node, lqp.LiftNode) and node.zip_depth == 0:
        donors.append(node.donor)
        node = node.producer
    return node, donors


def strip_axis(node: Node, axis: int, mk: Interner, shape_only: bool = False) -> Node | None:
    """The value without `axis` when `node` is only repeated along it (a
    broadcast axis of some lift), else None. With `shape_only`, any node of
    the right shape will do (the result is used as a donor), so a lift whose
    producer's only own axis is the stripped one gives its donor."""
    c = card(node)
    if axis >= len(c):
        return node
    match node:
        case lqp.LiftNode(producer=p, donor=d, zip_depth=z):
            if axis >= len(card(d)):
                if shape_only and axis == len(c) - 1 and len(card(p)) - z == 1:
                    return d
                inner = strip_axis(p, axis - len(card(d)) + z, mk, shape_only)
                return None if inner is None else mk.lift(inner, d, z)
            if axis < z:
                return None
            # A broadcast axis of the donor: the producer does not vary along it.
            shape = strip_axis(d, axis, mk, shape_only=True)
            if shape is None:
                return None
            if z == len(card(shape)):
                # Nothing left to broadcast over: p itself, if it has no axes
                # of its own past the zipped ones.
                return p if len(card(p)) == z else None
            return mk.lift(p, shape, z)
    return None


def key_equality(pred: Node, mk: Interner | None = None) -> tuple[Node, Node, Node] | None:
    """(ki, ko, prefix_shape) when `pred`, at cardinality P + (B,), is
    `inner = outer`: one side is a key ki at (B,) repeated over P (a chain
    of zip-0 lifts), the other a value ko at P repeated along B."""
    if not (isinstance(pred, lqp.BinaryExprNode) and pred.op.symbol == "="):
        return None
    c = card(pred)
    if not c:
        return None
    axis = len(c) - 1
    for inner, outer in ((pred.left, pred.right), (pred.right, pred.left)):
        ki, donors = peel(inner)
        if len(card(ki)) != 1 or not donors:
            continue
        if isinstance(ki.output_type.element, FloatType):
            # Floats compare with == but NaN does not equal itself, and an
            # index would find NaN by identity.
            continue
        if mk is None:
            from nql.optimizer.core import Interner as _I

            mk = _I(share=False)
        ko = strip_axis(outer, axis, mk)
        if ko is None or card(ko) != c[:-1]:
            continue
        return ki, ko, donors[0]
    return None


def _conjuncts(pred: Node) -> list[Node]:
    if isinstance(pred, lqp.BinaryExprNode) and pred.op.symbol == "and":
        return _conjuncts(pred.left) + _conjuncts(pred.right)
    return [pred]


def split_key_conjunction(node: Node, mk: Interner) -> Node | None:
    match node:
        case lqp.FilterNode(input=x, predicate=pred) | OuterFilterNode(input=x, predicate=pred):
            pass
        case _:
            return None
    parts = _conjuncts(pred)
    if len(parts) < 2:
        return None
    eq = next((p for p in parts if key_equality(p, mk) is not None), None)
    if eq is None:
        return None
    rest_parts = [p for p in parts if p is not eq]
    if not rest_parts:
        # Every conjunct is eq (hash-consing made `eq and eq` one node twice).
        return mk.outer_filter(x, eq)
    rest = rest_parts[0]
    for p in rest_parts[1:]:
        rest = mk.binary("and", rest, p)
    return mk.outer_filter(mk.outer_filter(x, eq), mk.outer_filter(rest, eq))


def lookup_by_key(node: Node, mk: Interner) -> Node | None:
    """A restriction, at the first axis of a repeated inner value y, by a key
    equality: a lookup of y."""
    match node:
        case lqp.FilterNode(input=x, predicate=pred) | OuterFilterNode(input=x, predicate=pred):
            pass
        case _:
            return None
    y, donors = peel(x)
    if not donors:
        return None
    found = key_equality(pred, mk)
    if found is None:
        return None
    ki, ko, _ = found
    if len(card(pred)) != len(card(x)) - len(card(y)) + 1 or card(y)[:1] != card(ki):
        return None
    return mk.lookup(y, ki, ko, pred)


def semi_join(node: Node, mk: Interner) -> Node | None:
    """any(c) where a conjunct of c is a key equality eq -> any(c restricted
    to the rows eq keeps): the rows eq drops have c false and do not change
    `any`. Turns `any(t.(k = outer_k and ...))` (EXISTS) into a lookup."""
    match node:
        case lqp.AggregateNode(op=op, operand=c) if op.name == "any":
            pass
        case _:
            return None
    eq = next((p for p in _conjuncts(c) if key_equality(p, mk) is not None), None)
    if eq is None or len(card(eq)) > len(card(c)):
        return None
    if len(card(node)) >= len(card(eq)):  # eq's axis must be one the aggregate folds
        return None
    return mk.aggregate("any", mk.outer_filter(c, eq), len(card(node)))


JOIN = [semi_join, split_key_conjunction, lookup_by_key]
