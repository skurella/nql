"""The rewrite rules as hand-written Python functions (approach A).

Each rule is `rule(node, mk) -> node | None`: the replacement for `node`
built through the interner `mk`, or None when the rule does not apply.
Rules look only at `node` and its children's kinds, params and types: no
use-lists, no global analysis. Types are never stated: `mk` infers them.

Rule families:

- shortcut: read a field of a node whose field is a known node.
- fold: evaluate operators on literals.
- lift: move work out of a lift (compute once, broadcast the result) and
  push field reads into it; fuse lifts; simplify donors and projection
  inputs, which are read only for their shape.
- restrict: push a filter towards the leaves. A filter of axis `a` of any
  value is the same filter applied to every input the value is computed
  pointwise from at axis `a`; `OuterFilterNode` carries a filter at an outer
  axis until it reaches a node at the predicate's cardinality.
"""

from __future__ import annotations

from collections.abc import Callable

from nql.optimizer.core import Interner, Node, OuterFilterNode
from nql.planner import lqp

type Rule = Callable[[Node, Interner], Node | None]

# Operators that never raise; a rule that may evaluate an operator on
# values the original plan did not evaluate it on is limited to these.
TOTAL_BINARY = {"=", "!=", "<", "<=", ">", ">=", "and", "or"}
# Arithmetic that never raises when both operands have the same element type
# (Python ints do not overflow; float overflow gives inf). An int too large
# for a float raises OverflowError when mixed with a float.
TOTAL_SAME_TYPE = {"+", "-", "*"}


def total_binary(symbol: str, left: object, right: object) -> bool:
    """`left`/`right` are the operands' element types."""
    return symbol in TOTAL_BINARY or (symbol in TOTAL_SAME_TYPE and left == right)


TOTAL_AGGREGATES = {"count", "sum", "any", "all"}


def card(node: Node) -> tuple[object, ...]:
    return node.output_type.cardinality


def rel_empty(producer: Node, access: Node) -> bool:
    """The accessed field adds no axes to its producer's."""
    return len(card(access)) == len(card(producer))


# --- shortcut -------------------------------------------------------------------


def field_of_projection(node: Node, mk: Interner) -> Node | None:
    """FieldAccess(Projection{.., f: x, ..}, f) -> x"""
    match node:
        case lqp.FieldAccessNode(producer=lqp.ProjectionNode(fields=fields), field_name=name):
            return dict(fields)[name]
    return None


# --- fold -----------------------------------------------------------------------


def fold_binary(node: Node, mk: Interner) -> Node | None:
    """Binary(op, Lit a, Lit b) -> Lit(a op b), unless it raises."""
    match node:
        case lqp.BinaryExprNode(
            op=op, left=lqp.LiteralNode(value=a), right=lqp.LiteralNode(value=b)
        ):
            try:
                value = op.apply(a, b)
            except ArithmeticError:  # division by zero, overflow
                return None
            return mk.literal(value)  # type: ignore[arg-type]
    return None


def fold_unary(node: Node, mk: Interner) -> Node | None:
    match node:
        case lqp.UnaryExprNode(op=op, operand=lqp.LiteralNode(value=a)):
            return mk.literal(op.apply(a))  # type: ignore[arg-type]
    return None


# --- lift -----------------------------------------------------------------------


def field_into_lift(node: Node, mk: Interner) -> Node | None:
    """FieldAccess(Lift(p, d, z), f) -> Lift(FieldAccess(p, f), d, z):
    read the field before repeating the value."""
    match node:
        case lqp.FieldAccessNode(
            producer=lqp.LiftNode(producer=p, donor=d, zip_depth=z), field_name=name
        ):
            return mk.lift(mk.field_access(p, name), d, z)
    return None


def binary_out_of_lift(node: Node, mk: Interner) -> Node | None:
    """Binary(op, Lift(a, d, z), Lift(b, d', z)) -> Lift(Binary(op, a, b), d, z)
    when a and b are at one cardinality and d, d' are (so d and d' have the
    same shape). Evaluates op on every element of a and b, also those the
    donor has no rows for, so only for operators that never raise."""
    match node:
        case lqp.BinaryExprNode(
            op=op,
            left=lqp.LiftNode(producer=a, donor=d, zip_depth=z),
            right=lqp.LiftNode(producer=b, donor=d2, zip_depth=z2),
        ) if (
            z == z2
            and card(a) == card(b)
            and card(d) == card(d2)
            and total_binary(op.symbol, a.output_type.element, b.output_type.element)
        ):
            return mk.lift(mk.binary(op.symbol, a, b), d, z)
    return None


def unary_out_of_lift(node: Node, mk: Interner) -> Node | None:
    match node:
        case lqp.UnaryExprNode(op=op, operand=lqp.LiftNode(producer=a, donor=d, zip_depth=z)):
            return mk.lift(mk.unary(op.symbol, a), d, z)
    return None


def aggregate_out_of_lift(node: Node, mk: Interner) -> Node | None:
    """Agg(Lift(p, d, z)) keeping k >= len(d) axes -> Lift(Agg(p) keeping
    z + k - len(d) axes, d, z): the aggregate folds only axes of the repeated
    value p, so fold p once per zipped row and repeat the result. Folds p
    also where the donor has no rows, so only for aggregates that never
    raise."""
    match node:
        case lqp.AggregateNode(op=op, operand=lqp.LiftNode(producer=p, donor=d, zip_depth=z)) if (
            len(card(node)) >= len(card(d)) and op.name in TOTAL_AGGREGATES
        ):
            return mk.lift(mk.aggregate(op.name, p, z + len(card(node)) - len(card(d))), d, z)
    return None


def lift_reassociate(node: Node, mk: Interner) -> Node | None:
    """Lift(x, Lift(q, d, 0), 0) -> Lift(Lift(x, q, 0), d, 0): repeating x
    over (d's rows, q's rows) is repeating x over q's rows, then the result
    over d's. Moves the broadcast over the outermost rows to the top, where
    `binary_out_of_lift` and `aggregate_out_of_lift` can see that a whole
    computation is the same for every outer row."""
    match node:
        case lqp.LiftNode(
            producer=x, donor=lqp.LiftNode(producer=q, donor=d, zip_depth=0), zip_depth=0
        ) if card(q):
            return mk.lift(mk.lift(x, q, 0), d, 0)
    return None


def lift_common_broadcast(node: Node, mk: Interner) -> Node | None:
    """Lift(Lift(a, D, 0), Lift(Q, D', 0), z), z >= len(D), D and D' at one
    cardinality -> Lift(Lift(a, Q, z - len(D)), D, 0): producer and donor
    both repeat over D's rows and the lift zips all of them, so lift a onto Q
    first and repeat the result over D."""
    match node:
        case lqp.LiftNode(
            producer=lqp.LiftNode(producer=a, donor=d, zip_depth=0),
            donor=lqp.LiftNode(producer=q, donor=d2, zip_depth=0),
            zip_depth=z,
        ) if card(d) == card(d2) and z >= len(card(d)) and z - len(card(d)) < len(card(q)):
            return mk.lift(mk.lift(a, q, z - len(card(d))), d, 0)
    return None


def lift_of_lift(node: Node, mk: Interner) -> Node | None:
    """Lift(Lift(p, d1, z1), d2, len(d1)) -> Lift(p, d2, z1): the outer lift
    zips every axis of d1, so the inner one only repeats p over axes d2
    has anyway."""
    match node:
        case lqp.LiftNode(
            producer=lqp.LiftNode(producer=p, donor=d1, zip_depth=z1), donor=d2, zip_depth=z2
        ) if z2 == len(card(d1)):
            return mk.lift(p, d2, z1)
    return None


def shape_source(node: Node) -> Node | None:
    """A smaller node with the same shape (cardinality and list lengths) as
    `node`, or None. A projection has its input's shape; a field with no
    axes of its own has its producer's; a lift that adds no producer axes
    has its donor's."""
    match node:
        case lqp.ProjectionNode(input=input_node) if input_node is not None:
            return input_node
        case lqp.FieldAccessNode(producer=producer) if rel_empty(producer, node):
            return producer
        case lqp.LiftNode(producer=p, donor=d, zip_depth=z) if len(card(p)) == z:
            return d
        case lqp.BinaryExprNode(left=left):
            return left
        case lqp.UnaryExprNode(operand=operand):
            return operand
    return None


def simplify_donor(node: Node, mk: Interner) -> Node | None:
    """A lift reads only its donor's shape: give it the shape's source."""
    match node:
        case lqp.LiftNode(producer=p, donor=d, zip_depth=z):
            source = shape_source(d)
            if source is not None:
                return mk.lift(p, source, z)
    return None


def simplify_projection_input(node: Node, mk: Interner) -> Node | None:
    """A table projection reads only its input's shape."""
    match node:
        case lqp.ProjectionNode(fields=fields, input=input_node) if input_node is not None:
            source = shape_source(input_node)
            if source is not None:
                return mk.projection(fields, source)
    return None


def identity_projection(node: Node, mk: Interner) -> Node | None:
    """Projection{f1: x.f1, .., fn: x.fn} over x's shape, listing every field
    of x in order -> x."""
    match node:
        case lqp.ProjectionNode(fields=fields) if fields:
            producers = {
                id(child.producer) if isinstance(child, lqp.FieldAccessNode) else None
                for _, child in fields
            }
            if len(producers) != 1 or None in producers:
                return None
            x = fields[0][1].producer
            if card(x) != card(node):
                return None
            if not all(child.field_name == name for name, child in fields):
                return None
            if x.output_type == node.output_type:
                return x
    return None


# --- restrict -------------------------------------------------------------------


def _restrict(mk: Interner, x: Node, predicate: Node) -> Node:
    return mk.outer_filter(x, predicate)


def restrict_down(node: Node, mk: Interner) -> Node | None:
    """Filter(x, p) or OuterFilter(x, p), axis a = len(p's cardinality) - 1,
    pushed into x when x computes axis a pointwise from its inputs."""
    match node:
        case lqp.FilterNode(input=x, predicate=pred) | OuterFilterNode(input=x, predicate=pred):
            pass
        case _:
            return None
    k = len(card(pred))
    a = k - 1

    def r(y: Node) -> Node:
        return _restrict(mk, y, pred)

    match x:
        case lqp.BinaryExprNode(op=op, left=left, right=right):
            return mk.binary(op.symbol, r(left), r(right))
        case lqp.UnaryExprNode(op=op, operand=operand):
            return mk.unary(op.symbol, r(operand))
        case lqp.FieldAccessNode(producer=producer, field_name=name) if len(card(producer)) >= k:
            return mk.field_access(r(producer), name)
        case lqp.LiftNode(producer=p, donor=d, zip_depth=z) if a < z:
            return mk.lift(r(p), r(d), z)
        case lqp.LiftNode(producer=p, donor=d, zip_depth=z) if a < len(card(d)):
            return mk.lift(p, r(d), z)
        case lqp.ProjectionNode(fields=fields, input=input_node) if input_node is not None:
            return mk.projection(tuple((n, r(c)) for n, c in fields), r(input_node))
        case lqp.AggregateNode(op=op, operand=operand) if len(card(x)) >= k:
            return mk.aggregate(op.name, r(operand), len(card(x)))
    return None


def restrict_inner(node: Node, mk: Interner) -> Node | None:
    """Restriction through a filter or group of a deeper axis. Not in the
    default rules: the inner filter's or group's alignment is minted from its
    predicate or input, which the restriction changes, so the result loses
    the alignment the original shared with every other reader of the inner
    node (a type change; values are equal)."""
    match node:
        case lqp.FilterNode(input=x, predicate=pred) | OuterFilterNode(input=x, predicate=pred):
            pass
        case _:
            return None
    k = len(card(pred))
    match x:
        case lqp.FilterNode(input=y, predicate=p) if len(card(y)) > k:
            return mk.filter(mk.outer_filter(y, pred), mk.outer_filter(p, pred))
        case lqp.GroupByNode(input=y, key=key) if len(card(y)) > k:
            return mk.group(mk.outer_filter(y, pred), mk.outer_filter(key, pred))
    return None


def filter_true(node: Node, mk: Interner) -> Node | None:
    """Filter(x, true) -> x, the predicate a (lifted) literal true. Every
    node that filters by one predicate at one axis shares the alignment that
    filter mints, so removing it must match outer filters too: otherwise a
    projection's input loses the alignment while its fields keep it."""
    match node:
        case lqp.FilterNode(input=x, predicate=pred) | OuterFilterNode(input=x, predicate=pred):
            pass
        case _:
            return None
    match pred:
        case lqp.LiteralNode(value=True):
            return x
        case lqp.LiftNode(producer=lqp.LiteralNode(value=True)):
            return x
    return None


SHORTCUT = [field_of_projection]
FOLD = [fold_binary, fold_unary]
LIFT = [
    field_into_lift,
    binary_out_of_lift,
    unary_out_of_lift,
    aggregate_out_of_lift,
    lift_of_lift,
    lift_reassociate,
    lift_common_broadcast,
    simplify_donor,
    simplify_projection_input,
    identity_projection,
]
RESTRICT = [restrict_down, filter_true]
ALL_RULES = SHORTCUT + FOLD + LIFT + RESTRICT
