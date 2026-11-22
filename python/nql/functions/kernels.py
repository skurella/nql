"""What an LQP node holds of an operator or aggregate, and the executor
applies: its name, how it types one element, and how it computes a value.
Nothing here depends on the planner, so LQP nodes can hold kernels."""

from collections.abc import Callable
from dataclasses import dataclass

from nql.types import ElementType
from nql.values import Value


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
class Aggregate:
    """`resolve` types one element: it takes the operand's element type and
    returns the result's element type, or None if the aggregate does not
    apply. `apply` folds the list of element values to one result value.
    `accepts_lists` says whether the elements may be lists, and
    `accepts_optional_elements` whether they may be optional, as with
    `count`; `optional_result` says whether the result is optional, null for
    an empty input, as with `min`."""

    name: str
    resolve: Callable[[ElementType], ElementType | None]
    apply: Callable[[list[Value]], Value]
    accepts_lists: bool = False
    accepts_optional_elements: bool = False
    optional_result: bool = False
