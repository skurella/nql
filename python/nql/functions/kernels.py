"""Scalar functions (operators among them) and aggregates, declared by
their signatures (`nql/functions/signatures.py`), and the helpers their
implementations share. Nothing here depends on the planner, so LQP nodes
can hold kernels."""

from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass, field

from nql.errors import ExecutionError
from nql.functions.patterns import ListPattern, ResultPattern
from nql.functions.signatures import CallSignature, Signature, bind_signatures, check_signatures
from nql.types.element import PrimitiveType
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

# A scalar function's signatures have primitives for patterns; an aggregate's
# parameter is a list pattern and its result a primitive, an optional one or a variable.
type ScalarSignature = Signature[ScalarOp, ScalarApply, PrimitiveType, PrimitiveType]
type AggregateSignature = Signature[Aggregate, AggregateApply, ListPattern, ResultPattern]
type ScalarCallSignature = CallSignature[ScalarOp, ScalarApply, PrimitiveType, PrimitiveType]
type AggregateCallSignature = CallSignature[Aggregate, AggregateApply, ListPattern, ResultPattern]

# The name of the one parameter of an aggregate or unary operator, its operand.
OPERAND = "operand"


@dataclass(frozen=True)
class ScalarOp:
    """A scalar function, as an LQP node holds it: declared by the
    signatures of the element types it applies to, each with one or more
    parameters (`-` has signatures with one and with two). The result
    cardinality is decided by the LQP builder. The implementation of a
    signature takes one element per operand, never a list: the executor
    applies it pointwise.
    `takes_null_and_error_elements` says whether it gets elements that are
    null or error values and decides itself what they mean, as `and` and
    `or` do (`null or true` is `true`); otherwise an element that is an
    error value gives that error, and else a null element gives null. An
    implementation that raises ExecutionError or OverflowError gives an
    error value."""

    name: str
    signatures: tuple[ScalarSignature, ...]
    takes_null_and_error_elements: bool = field(kw_only=True)

    def __post_init__(self) -> None:
        check_signatures(self.name, self.signatures, minimum=1)
        bind_signatures(self, self.signatures)


@dataclass(frozen=True)
class Aggregate:
    """An aggregate: it folds a list to one value, through the
    implementation of its signature for the list's type. Each signature has
    one parameter, a list pattern. `takes_error_elements` says whether the
    implementation gets elements that are error values and decides itself
    what they mean, as `count`, `any` and `all` do; otherwise an error
    element makes the aggregate that error. An implementation that raises
    ExecutionError or OverflowError gives an error value."""

    name: str
    signatures: tuple[AggregateSignature, ...]
    takes_error_elements: bool = field(kw_only=True)

    def __post_init__(self) -> None:
        check_signatures(self.name, self.signatures, minimum=1, maximum=1)
        for signature in self.signatures:
            names = tuple(parameter.name for parameter in signature.parameters)
            assert names == (OPERAND,), f"{self.name}: signature names {names}, not ({OPERAND!r},)"
        bind_signatures(self, self.signatures)
