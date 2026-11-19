"""The declarations of functions and operators: their parameters and, for
operators and aggregates, how each is typed and applied. The planner types
calls and operators through them; LQP nodes hold them, so the executor
applies them without a catalog."""

from collections.abc import Callable
from dataclasses import dataclass
from enum import Enum
from typing import ClassVar

from nql.types import ElementType
from nql.values import Value


class Default(Enum):
    """An argument the LQP builder supplies when a call leaves out a
    parameter."""

    # The whole element, the `{*}` body: group's `by:` key.
    ALL_FIELDS = "all_fields"


@dataclass(frozen=True)
class NamedParameter:
    """A parameter passed by name, and the argument a call that leaves it out
    takes."""

    name: str
    default: Default


@dataclass(frozen=True)
class BinaryOp:
    """`resolve` types one pair of elements: it takes the operands' element
    types and returns the result's element type, or None if the operator
    does not apply. The result cardinality is decided separately, by the
    LQP builder."""

    symbol: str
    resolve: Callable[[ElementType, ElementType], ElementType | None]
    apply: Callable[[Value, Value], Value]


@dataclass(frozen=True)
class UnaryOp:
    """`resolve` types one element: it takes the operand's element type and
    returns the result's element type, or None if the operator does not
    apply. The result has the operand's cardinality, which the LQP builder
    applies."""

    symbol: str
    resolve: Callable[[ElementType], ElementType | None]
    apply: Callable[[Value], Value]


@dataclass(frozen=True)
class ListFunction:
    """A function that takes its input whole at its enclosing context K. Each
    subclass is one way the planner and executor handle such a function, and
    declares the parameters all its instances share: positional ones, passed
    by position only, then named ones."""

    name: str

    positional_parameters: ClassVar[tuple[str, ...]]
    named_parameters: ClassVar[tuple[NamedParameter, ...]] = ()


@dataclass(frozen=True)
class AggregateFunction(ListFunction):
    """Folds every axis of its operand past K into one value per row of K.
    The aggregates differ only in the data below; the planner and executor
    handle all of them with the same code.

    `resolve` types one element: it takes the operand's element type and
    returns the result's element type, or None if the aggregate does not
    apply. `apply` folds a flat list of element values to one result value;
    the executor walks K and concatenates the folded axes.

    Folding several axes into one flat list is order-independent only
    because all implemented aggregates are commutative; an order-sensitive
    aggregate would see values outermost axis first."""

    positional_parameters = ("operand",)

    resolve: Callable[[ElementType], ElementType | None]
    apply: Callable[[list[Value]], Value]


@dataclass(frozen=True)
class GroupFunction(ListFunction):
    """Partitions the rows of its input past K by a key, `group`."""

    positional_parameters = ("input",)
    named_parameters = (NamedParameter("by", Default.ALL_FIELDS),)


@dataclass(frozen=True)
class FlattenFunction(ListFunction):
    """Concatenates every axis of its input past K into one list, `flatten`."""

    positional_parameters = ("input",)
