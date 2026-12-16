"""Scalar functions (operators among them) and aggregates, each giving
its signature for the types it is applied to, which an LQP node holds, and
the helpers their implementations share. Nothing here depends on the
planner, so LQP nodes can hold kernels."""

from __future__ import annotations

from abc import ABC, abstractmethod
from collections.abc import Callable
from dataclasses import dataclass, field
from typing import Any

from nql.errors import ExecutionError
from nql.types.catalog import TypeCatalog
from nql.types.element import PrimitiveType, StructType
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


type ScalarApply = Callable[..., Value]
type AggregateApply = Callable[[list[Value]], Value]


@dataclass(frozen=True)
class ScalarOp(ABC):
    """A scalar function, as an LQP node holds it: applied to one element
    per argument, through the implementation of its signature for the
    arguments' element types (`signature_for`). The result cardinality is
    decided by the LQP builder. The implementation takes one element per
    argument, never a list: the executor applies it pointwise.
    `takes_null_and_error_elements` says whether it gets elements that are
    null or error values and decides itself what they mean, as `and` and
    `or` do (`null or true` is `true`); otherwise an element that is an
    error value gives that error, and else a null element gives null. An
    implementation that raises ExecutionError or OverflowError gives an
    error value."""

    name: str
    takes_null_and_error_elements: bool = field(kw_only=True)

    @property
    @abstractmethod
    def arities(self) -> frozenset[int]:
        """How many arguments a call may give: one, two, or either (`-`)."""

    @abstractmethod
    def signature_for(
        self, arguments: tuple[NqlType, ...], type_catalog: TypeCatalog
    ) -> ScalarSignature | str:
        """The function's signature for arguments whose elements, one per row,
        have the types `arguments` (as many as one of `arities`), or a
        message saying why there is none. The signature's parameters are the
        element types it takes: each argument's own, or, where it must be
        converted first by a conversion `type_catalog` declares implicit
        (`1 + 1.5`), the type it is converted to."""


@dataclass(frozen=True)
class ScalarSignature:
    """A scalar function's signature for one list of argument element types,
    which `ScalarOp.signature_for` gives and a `FunctionNode` holds: the
    function that declares it, the element type each parameter takes (after
    an implicit cast where there is one), the result's element type, and the
    implementation. Unlike a declared `Signature` it holds whole types: the
    result says whether it may be null. `parameter_names` names each
    parameter, each name once: `left` and `right` for a binary operator."""

    declared_by: ScalarOp
    parameters: tuple[NqlType, ...]
    result: NqlType
    apply: ScalarApply
    parameter_names: tuple[str, ...]

    def __post_init__(self) -> None:
        assert len(self.parameter_names) == len(self.parameters), (
            f"parameter names {self.parameter_names} for parameters {self.parameters}"
        )
        assert len(set(self.parameter_names)) == len(self.parameter_names), (
            f"parameter names {self.parameter_names} repeat a name"
        )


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
        the folded list, or a message saying why there is
        none. The signature's `element` is the one it takes: `element` itself,
        or, where `element` must be converted first by a conversion
        `type_catalog` declares implicit (`avg` of ints), the type it is
        converted to."""


@dataclass(frozen=True)
class AggregateSignature:
    """An aggregate's signature for one type of element, which
    `Aggregate.signature_for` gives and an `AggregateNode` holds: the
    aggregate that declares it, the type of one element it folds (after an
    implicit cast where there is one), the type of the result, one per row
    of the enclosing context, and the implementation. Unlike a declared
    `Signature` it holds whole types: the element may be a list, a struct or optional (`count`),
    and the result says whether it is optional (`min` of an empty list)."""

    declared_by: Aggregate
    element: NqlType
    result: NqlType
    apply: AggregateApply


# How two values compare in order: -1 when the left comes first, 0 when they
# are equal, 1 when it comes after; null, or an error value, where that is
# unknown.
type OrderOutcome = int | None | ErrorValue

# Whether two values are equal: a bool; null, or an error value, where that is
# unknown.
type EqualityOutcome = bool | None | ErrorValue


def _of_present[Outcome: Value](
    compare_present: Callable[[Value, Value], Outcome],
) -> Callable[[Value, Value], Outcome | None | ErrorValue]:
    """`compare_present` of two values, unless one is an error value or
    null: then that error (the left one first), or null."""

    def compare(left: Value, right: Value) -> Outcome | None | ErrorValue:
        if (error := error_among((left, right))) is not None:
            return error
        if left is None:
            return None
        if right is None:
            return None
        return compare_present(left, right)

    return compare


def compare_in_order(
    element: NqlType, type_catalog: TypeCatalog
) -> Callable[[Value, Value], OrderOutcome]:
    """How two values of `element`, an ordered type that is not a list,
    compare in order (docs/language/operators.md): a primitive's present
    values as the type catalog's `Comparison` orders them; a struct field by
    field, the first field whose sides are not equal deciding. A value that is
    an error value, or else null, gives that error or null: for a field, only
    when it is reached before the result is decided."""
    match element.kind:
        case PrimitiveType() as primitive:
            comparison = type_catalog.comparison(primitive)
            assert comparison is not None, f"{primitive.name} has no comparison"
            assert comparison.ordered, f"{primitive.name} is not ordered"
            compare_as = comparison.compare_as

            def compare_present(left: Value, right: Value) -> OrderOutcome:
                left_as, right_as = compare_as(left), compare_as(right)
                return (left_as > right_as) - (left_as < right_as)

        case StructType(fields=fields):
            field_compares = tuple(
                (field_def.name, compare_in_order(field_def.field_type, type_catalog))
                for field_def in fields
            )

            def compare_present(left: Value, right: Value) -> OrderOutcome:
                assert isinstance(left, dict)
                assert isinstance(right, dict)
                for name, compare in field_compares:
                    outcome = compare(left[name], right[name])
                    if outcome != 0:
                        return outcome
                return 0

        case kind:
            raise AssertionError(f"compare in order: {kind} is not ordered")

    return _of_present(compare_present)


def compare_for_equality(
    element: NqlType, type_catalog: TypeCatalog
) -> Callable[[Value, Value], EqualityOutcome]:
    """Whether two values of `element`, a type with equality that is not a
    list, are equal (docs/language/operators.md): a primitive's present
    values as the type catalog's `Comparison` says; a struct's fields
    combined as by `and`, so a field that differs gives `false` wherever it
    is, and otherwise a field that is an error value, or else null, gives
    that error or null. A value that is an error value, or else null, gives
    that error or null."""
    match element.kind:
        case PrimitiveType() as primitive:
            comparison = type_catalog.comparison(primitive)
            assert comparison is not None, f"{primitive.name} has no comparison"
            compare_as = comparison.compare_as

            def compare_present(left: Value, right: Value) -> EqualityOutcome:
                return compare_as(left) == compare_as(right)

        case StructType(fields=fields):
            field_compares = tuple(
                (field_def.name, compare_for_equality(field_def.field_type, type_catalog))
                for field_def in fields
            )

            def compare_present(left: Value, right: Value) -> EqualityOutcome:
                assert isinstance(left, dict)
                assert isinstance(right, dict)
                outcomes: list[Value] = [
                    compare(left[name], right[name]) for name, compare in field_compares
                ]
                if any(outcome is False for outcome in outcomes):
                    return False
                if (error := error_among(outcomes)) is not None:
                    return error
                if any(outcome is None for outcome in outcomes):
                    return None
                return True

        case kind:
            raise AssertionError(f"compare for equality: {kind} has no equality")

    return _of_present(compare_present)


# A Python sort key: `sorted` orders values by what it gives for them.
type SortKey = Callable[[Value], Any]


def sort_key(element: NqlType, type_catalog: TypeCatalog) -> SortKey:
    """The Python sort key that orders values of `element`, an ordered type
    that is not a list, as `sort` does (docs/language/sort.md): a
    primitive's present values as the type catalog's `Comparison` orders
    them, as `<` does; a struct field by field, the first field whose sides
    are not equal deciding; and null after every present value, at every
    level. It takes no error values: `sort` fails a list whose keys hold
    one."""
    present_key: SortKey
    match element.kind:
        case PrimitiveType() as primitive:
            comparison = type_catalog.comparison(primitive)
            assert comparison is not None, f"{primitive.name} has no comparison"
            assert comparison.ordered, f"{primitive.name} is not ordered"
            present_key = comparison.compare_as
        case StructType(fields=fields):
            field_keys = tuple(
                (field_def.name, sort_key(field_def.field_type, type_catalog))
                for field_def in fields
            )

            def struct_key(value: Value) -> Any:
                assert isinstance(value, dict)
                return tuple(key(value[name]) for name, key in field_keys)

            present_key = struct_key

        case kind:
            raise AssertionError(f"sort key: {kind} is not ordered")

    def key(value: Value) -> Any:
        assert not isinstance(value, ErrorValue), "a sort key of an error value"
        if value is None:
            return (1,)
        return (0, present_key(value))

    return key
