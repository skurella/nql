"""What an LQP node holds of an operator or aggregate, and the executor
applies: its name, how it types one element, and how it computes a value.
Nothing here depends on the planner, so LQP nodes can hold kernels."""

from collections.abc import Callable
from dataclasses import dataclass, field
from typing import cast, overload

from nql.errors import ExecutionError
from nql.types import ElementType, NqlType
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
    """`result_type` types the aggregate: it takes the type of one element
    of the list it folds (`element_type`) and returns the type of its
    result, one per row of the enclosing context, or a message saying why
    the aggregate does not apply. `apply` folds the list of element values
    to one result value. `takes_error_elements` says whether `apply` gets
    elements that are error values and decides itself what they mean, as
    `count`, `any` and `all` do; otherwise an error element makes the
    aggregate that error. `apply` may raise OverflowError, as `avg` of a
    huge int does; the executor turns it into an error value."""

    name: str
    result_type: Callable[[NqlType], NqlType | str]
    apply: Callable[[list[Value]], Value]
    takes_error_elements: bool = field(kw_only=True)


def element_type(operand_type: NqlType, context_depth: int) -> NqlType:
    """The type of one element of the list `operand_type` holds along axis
    `context_depth`: its element, with the axes after that one."""
    return NqlType(
        operand_type.element,
        operand_type.cardinality[context_depth + 1 :],
        optional=operand_type.optional,
    )
