"""What an LQP node holds of an operator or aggregate, and the executor
applies: its name, how it types one element, and how it computes a value.
Nothing here depends on the planner, so LQP nodes can hold kernels."""

from collections.abc import Callable
from dataclasses import dataclass, field
from typing import cast, overload

from nql.errors import ExecutionError
from nql.types import ElementType
from nql.values import ErrorValue, Value, error_among


def attempt(compute: Callable[[], Value]) -> Value:
    """The value `compute` gives, or the error value of its failure: an
    ExecutionError, or Python's OverflowError for a number too large for a
    float."""
    try:
        return compute()
    except ExecutionError as error:
        return ErrorValue(str(error))
    except OverflowError:
        return ErrorValue("operand or result too large for a float")


@overload
def per_element(scalar: Callable[[Value], Value]) -> Callable[[Value], Value]: ...
@overload
def per_element(scalar: Callable[[Value, Value], Value]) -> Callable[[Value, Value], Value]: ...
def per_element(scalar: Callable[..., Value]) -> Callable[..., Value]:
    """Applies a scalar function pointwise over operands of the same
    cardinality: lists are walked in parallel, and the function is called
    on the scalars at each position. The LQP lifts an operand that is one
    value per row to the others, so operands are either all lists or all
    scalars. An operand that is an error value gives that error, a list as
    a whole or an element; otherwise a null operand gives null. A scalar
    function signals a failure by raising ExecutionError (or Python's
    OverflowError), which gives an error value."""

    def wrapped(*operands: Value) -> Value:
        if (error := error_among(operands)) is not None:
            return error
        if any(operand is None for operand in operands):
            return None
        if all(isinstance(operand, list) for operand in operands):
            lists = cast(list[list[Value]], operands)
            return [wrapped(*elements) for elements in zip(*lists, strict=True)]
        assert not any(isinstance(operand, list) for operand in operands)
        return attempt(lambda: scalar(*operands))

    return wrapped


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
    `accepts_lists` says whether the elements may be lists, as with
    `count`; `accepts_optional_elements` whether they may be null, as with
    `count`, which counts them; and `optional_result` whether the result
    may be null, as with `min` of an empty list. `takes_error_elements` says whether
    `apply` gets elements that are error values and decides itself what
    they mean, as `count`, `any` and `all` do; otherwise an error element
    makes the aggregate that error. Unlike an operator's, `apply` may raise
    OverflowError, as `avg` of a huge int does; the executor turns it into
    an error value."""

    name: str
    resolve: Callable[[ElementType], ElementType | None]
    apply: Callable[[list[Value]], Value]
    accepts_lists: bool = field(kw_only=True)
    accepts_optional_elements: bool = field(kw_only=True)
    optional_result: bool = field(kw_only=True)
    takes_error_elements: bool = field(default=False, kw_only=True)
