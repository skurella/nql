"""Operators and aggregates, declared by their signatures
(`nql/functions/signatures.py`), and the helpers their implementations
share. Nothing here depends on the planner, so LQP nodes can hold kernels."""

from __future__ import annotations

from abc import ABC, abstractmethod
from collections.abc import Callable
from dataclasses import dataclass, field
from typing import Any, cast, overload

from nql.errors import ExecutionError
from nql.functions.signatures import Signature, bind_signatures, check_signatures
from nql.types.catalog import TypeCatalog
from nql.types.element import ElementType, PrimitiveType, StructType
from nql.types.type import NqlType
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


type BinaryApply = Callable[[Value, Value], Value]
type UnaryApply = Callable[[Value], Value]
type AggregateApply = Callable[[list[Value]], Value]


@dataclass(frozen=True)
class BinaryOp:
    """A binary operator, declared by the signatures of the pairs of
    element types it applies to. The result cardinality is decided
    separately, by the LQP builder."""

    name: str
    signatures: tuple[Signature[BinaryOp, BinaryApply], ...]

    def __post_init__(self) -> None:
        check_signatures(self.name, self.signatures, 2)
        bind_signatures(self, self.signatures)


@dataclass(frozen=True)
class UnaryOp:
    """A unary operator, declared by the signatures of the element types it
    applies to. The result has the operand's cardinality, which the LQP
    builder applies."""

    name: str
    signatures: tuple[Signature[UnaryOp, UnaryApply], ...]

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
    element makes the aggregate that error. An implementation may raise
    OverflowError, as `avg` of a huge int does; the executor turns it into
    an error value."""

    name: str
    takes_error_elements: bool = field(kw_only=True)

    @abstractmethod
    def signature_for(self, element: NqlType) -> AggregateSignature | str:
        """The aggregate's signature for exactly `element`, the type of one
        element of the folded list relative to it, or a message saying why
        there is none."""


@dataclass(frozen=True)
class AggregateSignature:
    """An aggregate's signature for one type of element, which
    `Aggregate.signature_for` gives and an `AggregateNode` holds: the
    aggregate that declares it, the type of one element of the folded list
    relative to it, the type of the result, one per row of the enclosing
    context, and the implementation. Unlike a declared `Signature` it holds
    whole types: the element may be a list, a struct or optional (`count`),
    and the result says whether it is optional (`min` of an empty list)."""

    declared_by: Aggregate
    element: NqlType
    result: NqlType
    apply: AggregateApply


class _Reversed:
    """A sort key that orders in reverse: a descending direction."""

    __slots__ = ("key",)

    def __init__(self, key: object) -> None:
        self.key = key

    def __lt__(self, other: _Reversed) -> bool:
        return cast(Any, other.key) < self.key

    def __eq__(self, other: object) -> bool:
        match other:
            case _Reversed(key=other_key):
                return self.key == other_key
            case _:
                return False

    def __hash__(self) -> int:
        return hash(self.key)


type SortKey = Callable[[Value], Any]


def sort_key(element: ElementType, type_catalog: TypeCatalog, *, descending: bool) -> SortKey:
    """A Python sort key for values of `element`, an orderable element (see
    `orderability_problem`): a primitive's present values as its type
    catalog orders them, a struct field by field, each ascending; null after
    every present value; and all of it reversed when `descending` (the
    language's rules)."""
    present_key: SortKey
    match element:
        case PrimitiveType():
            present_key = type_catalog.present_key(element)
        case StructType(fields=fields):
            present_key = struct_sort_key(
                tuple(
                    (field.name, sort_key(field.field_type.element, type_catalog, descending=False))
                    for field in fields
                )
            )

    def ascending_key(value: Value) -> Any:
        if value is None:
            return (1,)
        return (0, present_key(value))

    if descending:
        return lambda value: _Reversed(ascending_key(value))
    return ascending_key


def struct_sort_key(field_keys: tuple[tuple[str, SortKey], ...]) -> SortKey:
    """A sort key for a struct, by its fields in order, each by its key."""

    def key(value: Value) -> Any:
        assert isinstance(value, dict)
        return tuple(field_key(value[name]) for name, field_key in field_keys)

    return key
