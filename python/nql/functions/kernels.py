"""What an LQP node holds of an operator or aggregate, and the executor
applies: its name, the signatures it is declared by, and the signature the
LQP builder chose for a call, whose implementation computes a value.
Nothing here depends on the planner, so LQP nodes can hold kernels."""

from abc import ABC, abstractmethod
from collections.abc import Callable
from dataclasses import dataclass, field
from typing import cast, overload

from nql.errors import ExecutionError
from nql.types.element import ElementType, PrimitiveType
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
class Signature[Apply]:
    """An operator or aggregate declared for one list of parameter element
    types: the element type of each parameter (for an aggregate, of one
    element of the list it folds), the result's element type, and the
    implementation. Whether the result is optional is decided as for any
    call of it: an operand that is null, `min` of an empty list."""

    parameters: tuple[PrimitiveType, ...]
    result: PrimitiveType
    apply: Apply


def matching_signature[Apply](
    signatures: tuple[Signature[Apply], ...], arguments: tuple[ElementType, ...]
) -> Signature[Apply] | None:
    """The signature declared for exactly these argument element types, or
    None."""
    for signature in signatures:
        if signature.parameters == arguments:
            return signature
    return None


def check_signatures[Apply](
    owner: str, signatures: tuple[Signature[Apply], ...], arity: int
) -> None:
    """Each signature has `arity` parameters, and no two have the same."""
    for signature in signatures:
        assert len(signature.parameters) == arity, (
            f"{owner}: signature {signature.parameters} takes"
            f" {len(signature.parameters)} parameter(s), not {arity}"
        )
    parameters = [signature.parameters for signature in signatures]
    assert len(parameters) == len(set(parameters)), f"{owner}: a signature is declared twice"


@dataclass(frozen=True)
class BinaryOp:
    """A binary operator, declared by the signatures of the pairs of
    element types it applies to. The result cardinality is decided
    separately, by the LQP builder."""

    symbol: str
    signatures: tuple[Signature[BinaryApply], ...]

    def __post_init__(self) -> None:
        check_signatures(self.symbol, self.signatures, 2)


@dataclass(frozen=True)
class UnaryOp:
    """A unary operator, declared by the signatures of the element types it
    applies to. The result has the operand's cardinality, which the LQP
    builder applies."""

    symbol: str
    signatures: tuple[Signature[UnaryApply], ...]

    def __post_init__(self) -> None:
        check_signatures(self.symbol, self.signatures, 1)


@dataclass(frozen=True)
class Aggregate(ABC):
    """An aggregate: it folds a list to one value, through the
    implementation of the signature for the list's elements.
    `optional_result` says whether the result may be null (`min` of an
    empty list). `takes_error_elements` says whether the implementation
    gets elements that are error values and decides itself what they mean,
    as `count`, `any` and `all` do; otherwise an error element makes the
    aggregate that error. An implementation may raise OverflowError, as
    `avg` of a huge int does; the executor turns it into an error value."""

    name: str
    optional_result: bool = field(kw_only=True)
    takes_error_elements: bool = field(kw_only=True)

    @abstractmethod
    def signature_for(self, element: NqlType) -> Signature[AggregateApply] | str:
        """The signature declared for exactly `element`, the type of one
        element of the folded list relative to it, or a message saying why
        there is none."""

    def result_type(self, signature: Signature[AggregateApply]) -> NqlType:
        """The type of the result, one per row of the enclosing context."""
        return NqlType(signature.result, optional=self.optional_result)
