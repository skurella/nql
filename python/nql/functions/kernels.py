"""Operators and aggregates, declared by their signatures
(`nql/functions/signatures.py`), and the helpers their implementations
share. Nothing here depends on the planner, so LQP nodes can hold kernels."""

from __future__ import annotations

from abc import ABC, abstractmethod
from collections.abc import Callable
from dataclasses import dataclass, field
from typing import Any, overload

from nql.errors import ExecutionError
from nql.functions.signatures import Signature, bind_signatures, check_signatures
from nql.types.catalog import TypeCatalog
from nql.types.type import NqlType
from nql.values import ErrorValue, Value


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


type BinaryApply = Callable[[Value, Value], Value]
type UnaryApply = Callable[[Value], Value]
type AggregateApply = Callable[[list[Value]], Value]


@overload
def typed(value_class: type, operation: Callable[[Any], Value]) -> UnaryApply: ...
@overload
def typed(value_class: type, operation: Callable[[Any, Any], Value]) -> BinaryApply: ...
def typed(value_class: type, operation: Callable[..., Value]) -> Callable[..., Value]:
    """`operation` of one element per operand, each a value of
    `value_class`, the Python class of its signature's parameter types:
    `int` for `int`, `bool` for `bool`."""

    def checked(*operands: Value) -> Value:
        for operand in operands:
            assert type(operand) is value_class, (
                f"{operand!r} is not a value of {value_class.__name__}"
            )
        return operation(*operands)

    return checked


def typed_fold(value_class: type, fold: Callable[[list[Value]], Value]) -> AggregateApply:
    """`fold` of a list whose elements are values of `value_class`, the
    Python class of its signature's parameter type."""

    def checked(values: list[Value]) -> Value:
        for value in values:
            assert type(value) is value_class, f"{value!r} is not a value of {value_class.__name__}"
        return fold(values)

    return checked


@dataclass(frozen=True)
class BinaryOp:
    """A binary operator, declared by the signatures of the pairs of
    element types it applies to. The result cardinality is decided
    separately, by the LQP builder. The implementation of a signature takes
    one element per operand, never a list: the executor applies it
    pointwise. `takes_null_and_error_elements` says whether it gets elements
    that are null or error values and decides itself what they mean, as
    `and` and `or` do (`null or true` is `true`); otherwise an element that
    is an error value gives that error, and else a null element gives null.
    An implementation that raises ExecutionError or OverflowError gives an
    error value."""

    name: str
    signatures: tuple[Signature[BinaryOp, BinaryApply], ...]
    takes_null_and_error_elements: bool = field(kw_only=True)

    def __post_init__(self) -> None:
        check_signatures(self.name, self.signatures, 2)
        bind_signatures(self, self.signatures)


@dataclass(frozen=True)
class UnaryOp:
    """A unary operator, declared by the signatures of the element types it
    applies to. The result has the operand's cardinality, which the LQP
    builder applies. The implementation of a signature takes one element,
    never a list, and `takes_null_and_error_elements` says whether it gets
    elements that are null or error values, as for `BinaryOp`."""

    name: str
    signatures: tuple[Signature[UnaryOp, UnaryApply], ...]
    takes_null_and_error_elements: bool = field(kw_only=True)

    def __post_init__(self) -> None:
        check_signatures(self.name, self.signatures, 1)
        bind_signatures(self, self.signatures)


@dataclass(frozen=True)
class Aggregate(ABC):
    """An aggregate: it folds a list to one value, through the
    implementation of its signature for the list's elements
    (`signature_for`). `takes_error_elements` says whether the
    implementation gets elements that are error values and decides itself
    what they mean, as `count`, `any` and `all` do; otherwise an error
    element makes the aggregate that error. An implementation that raises
    ExecutionError or OverflowError gives an error value."""

    name: str
    takes_error_elements: bool = field(kw_only=True)

    @abstractmethod
    def signature_for(
        self, element: NqlType, type_catalog: TypeCatalog
    ) -> AggregateSignature | str:
        """The aggregate's signature for `element`, the type of one element of
        the folded list relative to it, or a message saying why there is
        none. The signature's `element` is the one it takes: `element` itself,
        or, where `element` must be converted first by a conversion
        `type_catalog` declares implicit (`avg` of ints), the type it is
        converted to."""


@dataclass(frozen=True)
class AggregateSignature:
    """An aggregate's signature for one type of element, which
    `Aggregate.signature_for` gives and an `AggregateNode` holds: the
    aggregate that declares it, the type of one element it folds, relative
    to the folded list (after an implicit cast where there is one), the type
    of the result, one per row of the enclosing context, and the
    implementation. Unlike a declared `Signature` it holds
    whole types: the element may be a list, a struct or optional (`count`),
    and the result says whether it is optional (`min` of an empty list)."""

    declared_by: Aggregate
    element: NqlType
    result: NqlType
    apply: AggregateApply
