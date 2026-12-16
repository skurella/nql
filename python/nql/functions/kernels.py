"""Scalar functions (operators among them) and aggregates, each giving
its signature for the types it is applied to, which an LQP node holds, and
the helpers their implementations share. Nothing here depends on the
planner, so LQP nodes can hold kernels."""

from __future__ import annotations

from abc import ABC, abstractmethod
from collections.abc import Callable
from dataclasses import dataclass, field

from nql.errors import ExecutionError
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
