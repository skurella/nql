"""Operators and aggregates, declared by their signatures, and what an LQP
node holds of them: the signature the LQP builder chose for a call, which
names the operator or aggregate that declares it, and whose implementation
the executor applies.
Nothing here depends on the planner, so LQP nodes can hold kernels."""

from __future__ import annotations

from abc import ABC, abstractmethod
from collections.abc import Callable
from dataclasses import dataclass, field
from enum import Enum
from typing import cast, overload

from nql.errors import ExecutionError
from nql.types.catalog import Conversion, TypeCatalog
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
class Signature[Declarer, Apply]:
    """An operator or aggregate declared for one list of parameter element
    types: the element type of each parameter (for an aggregate, of one
    element of the list it folds), the result's element type, and the
    implementation. Whether the result is optional is decided as for any
    call of it: an operand that is null, `min` of an empty list.

    `declared_by` is the operator or aggregate that declares the signature,
    which binds it when it is built (`bind_signatures`), so an LQP node
    holds only the signature. It is left out of comparison, hashing and
    repr, which would otherwise recurse into the declarer's signatures."""

    parameters: tuple[PrimitiveType, ...]
    result: PrimitiveType
    apply: Apply
    declared_by: Declarer = field(init=False, compare=False, repr=False)


def bind_signatures[Declarer, Apply](
    declarer: Declarer, signatures: tuple[Signature[Declarer, Apply], ...]
) -> None:
    """Binds each of `signatures` to `declarer`, which declares them. A
    signature is declared by one operator or aggregate only."""
    for signature in signatures:
        assert not hasattr(signature, "declared_by"), (
            f"signature {signature.parameters} is already declared by {signature.declared_by}"
        )
        object.__setattr__(signature, "declared_by", declarer)


def matching_signature[Declarer, Apply](
    signatures: tuple[Signature[Declarer, Apply], ...], arguments: tuple[ElementType, ...]
) -> Signature[Declarer, Apply] | None:
    """The signature declared for exactly these argument element types, or
    None."""
    for signature in signatures:
        if signature.parameters == arguments:
            return signature
    return None


@dataclass(frozen=True)
class SignatureChoice[Declarer, Apply]:
    """The signature chosen for a call, and per argument the conversion
    declared implicit that it needs, or None where the argument's element is
    the parameter's type. `count`, which reads no element, has no
    parameters and no conversions."""

    signature: Signature[Declarer, Apply]
    conversions: tuple[Conversion | None, ...]

    def __post_init__(self) -> None:
        parameters = self.signature.parameters
        assert len(self.conversions) == len(parameters), (
            f"{len(self.conversions)} conversions for parameters {parameters}"
        )
        for conversion, parameter in zip(self.conversions, parameters, strict=True):
            if conversion is not None:
                assert conversion.implicit, "an implicit cast of a conversion not declared implicit"
                assert conversion.target == parameter, (
                    f"a conversion to {conversion.target.name} for a parameter {parameter.name}"
                )


class NoSignature(Enum):
    """Why no signature is chosen for a call."""

    # No signature takes the arguments, as they are or converted.
    NONE_FITS = "none_fits"
    # Several take them with the same, fewest, conversions.
    TIE = "tie"


def choose_signature[Declarer, Apply](
    signatures: tuple[Signature[Declarer, Apply], ...],
    arguments: tuple[ElementType, ...],
    type_catalog: TypeCatalog,
) -> SignatureChoice[Declarer, Apply] | NoSignature:
    """The signature for a call whose arguments have these element types
    (docs/2026-12-05 type catalog and casts.md, decision 11). A signature
    fits when each argument is its parameter's type or converts to it by one
    conversion declared implicit; chains are not followed. Of those that fit,
    the one needing the fewest conversions in total is chosen, so an exact
    match wins; several with the fewest are a tie."""
    fits: list[SignatureChoice[Declarer, Apply]] = []
    for signature in signatures:
        assert len(signature.parameters) == len(arguments), (
            f"signature {signature.parameters} for {len(arguments)} argument(s)"
        )
        conversions: list[Conversion | None] = []
        for argument, parameter in zip(arguments, signature.parameters, strict=True):
            if argument == parameter:
                conversions.append(None)
            elif (conversion := type_catalog.implicit_conversion(argument, parameter)) is not None:
                conversions.append(conversion)
            else:
                break
        else:
            fits.append(SignatureChoice(signature, tuple(conversions)))
    if not fits:
        return NoSignature.NONE_FITS

    def conversion_count(choice: SignatureChoice[Declarer, Apply]) -> int:
        return sum(conversion is not None for conversion in choice.conversions)

    fewest = min(conversion_count(choice) for choice in fits)
    best = [choice for choice in fits if conversion_count(choice) == fewest]
    if len(best) > 1:
        return NoSignature.TIE
    return best[0]


def check_signatures[Declarer, Apply](
    owner: str, signatures: tuple[Signature[Declarer, Apply], ...], arity: int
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
    def signature_for(self, element: NqlType) -> Signature[Aggregate, AggregateApply] | str:
        """The signature declared for exactly `element`, the type of one
        element of the folded list relative to it, or a message saying why
        there is none."""

    def result_type(self, signature: Signature[Aggregate, AggregateApply]) -> NqlType:
        """The type of the result, one per row of the enclosing context."""
        return NqlType(signature.result, optional=self.optional_result)
