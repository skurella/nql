"""The declarations of functions and operators: how each is typed and
applied. The planner types calls and operators through them; LQP nodes hold
them, so the executor applies them without a catalog."""

from collections.abc import Callable
from dataclasses import dataclass

from nql.types import ElementType
from nql.values import Value


@dataclass(frozen=True)
class BinaryOp:
    """`resolve` types one pair of elements: it takes the operands' element
    types and returns the result's element type, or None if the operator
    does not apply. The result cardinality is decided separately, by the
    annotator."""

    symbol: str
    resolve: Callable[[ElementType, ElementType], ElementType | None]
    apply: Callable[[Value, Value], Value]


@dataclass(frozen=True)
class UnaryOp:
    """`resolve` types one element: it takes the operand's element type and
    returns the result's element type, or None if the operator does not
    apply. The result has the operand's cardinality, which the annotator
    applies."""

    symbol: str
    resolve: Callable[[ElementType], ElementType | None]
    apply: Callable[[Value], Value]


@dataclass(frozen=True)
class AggregateFunction:
    """A unary-shaped reducer. `resolve` types one element: it takes the
    operand's element type and returns the result's element type, or None
    if the aggregate does not apply. The result cardinality is decided
    separately, by the annotator. `apply` folds a flat list of element
    values to one result value — no broadcasting wrapper, since the
    executor handles the outer-list recursion and the flattening of the
    folded axes.

    Folding several axes into one flat list is order-independent only
    because all implemented aggregates are commutative; an order-sensitive
    aggregate would see values outermost axis first."""

    name: str
    resolve: Callable[[ElementType], ElementType | None]
    apply: Callable[[list[Value]], Value]
