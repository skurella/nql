"""Signatures: an operator or aggregate declared for one list of parameter
element types, and the choice of the signature for a call. An LQP node
holds the signature the LQP builder chose, which names the operator or
aggregate that declares it."""

from dataclasses import dataclass, field
from enum import Enum
from typing import Any

from nql.types.catalog import Conversion, TypeCatalog
from nql.types.element import ElementType, PrimitiveType


class PassedBy(Enum):
    """How a call gives a parameter its argument."""

    # By its place among the call's arguments.
    POSITION = "position"
    # By its name, `by: {status}`.
    NAME = "name"


class Default(Enum):
    """An argument the LQP builder supplies when a call leaves out a
    parameter."""

    # The whole element, the `{*}` struct: group's `by:` key.
    ALL_FIELDS = "all_fields"
    # The applied-to list as `value`, the `{value: it}` struct: group's `into:`.
    IT_AS_VALUE = "it_as_value"


@dataclass(frozen=True)
class Parameter[Type]:
    """A parameter of a function: its name, its `type`, how a call passes it
    and, for a parameter passed by name, the argument a call that leaves it
    out takes. `example` is an argument that would do, which an error about
    an invalid argument shows, or None where the declaration gives none. A
    signature's parameter has the element type it takes as its `type`; a
    list function's has `None`, as its arguments are not typed by the
    declaration."""

    name: str
    type: Type
    passed_by: PassedBy
    default: Default | None
    example: str | None

    def __post_init__(self) -> None:
        if self.passed_by is PassedBy.POSITION:
            assert self.default is None, f"parameter {self.name!r} is positional and has a default"


@dataclass(frozen=True)
class Signature[Declarer, Apply]:
    """An operator or aggregate declared for one list of parameter element
    types: the element type of each parameter (for an aggregate, of one
    element of the list it folds), the result's element type, and the
    implementation. Whether the result is optional is decided as for any
    call of it: an operand that is null, `min` of an empty list.
    Each parameter has a name, each name once: `left` and `right` for a
    binary operator; for an aggregate, the name of its operand. A parameter
    is passed by position and has no default.

    `declared_by` is the operator or aggregate that declares the signature,
    which binds it when it is built (`bind_signatures`), so an LQP node
    holds only the signature. It is left out of comparison, hashing and
    repr, which would otherwise recurse into the declarer's signatures."""

    parameters: tuple[Parameter[PrimitiveType], ...]
    result: PrimitiveType
    apply: Apply
    declared_by: Declarer = field(init=False, compare=False, repr=False)

    def __post_init__(self) -> None:
        names = tuple(parameter.name for parameter in self.parameters)
        assert len(set(names)) == len(names), f"parameter names {names} repeat a name"
        for parameter in self.parameters:
            assert parameter.passed_by is PassedBy.POSITION, (
                f"signature parameter {parameter.name!r} is not passed by position"
            )

    @property
    def parameter_types(self) -> tuple[PrimitiveType, ...]:
        """The element type of each parameter."""
        return tuple(parameter.type for parameter in self.parameters)


def bind_signatures[Declarer, Apply](
    declarer: Declarer, signatures: tuple[Signature[Declarer, Apply], ...]
) -> None:
    """Binds each of `signatures` to `declarer`, which declares them. A
    signature is declared by one operator or aggregate only."""
    for signature in signatures:
        assert not hasattr(signature, "declared_by"), (
            f"signature {signature.parameter_types} is already declared by {signature.declared_by}"
        )
        object.__setattr__(signature, "declared_by", declarer)


@dataclass(frozen=True)
class SignatureChoice[Declarer, Apply]:
    """The signature chosen for a call, and per argument the conversion
    declared implicit that it needs, or None where the argument's element is
    the parameter's type."""

    signature: Signature[Declarer, Apply]
    conversions: tuple[Conversion | None, ...]

    def __post_init__(self) -> None:
        parameters = self.signature.parameters
        assert len(self.conversions) == len(parameters), (
            f"{len(self.conversions)} conversions for parameters {self.signature.parameter_types}"
        )
        for conversion, parameter in zip(self.conversions, parameters, strict=True):
            if conversion is not None:
                assert conversion.implicit, "an implicit cast of a conversion not declared implicit"
                assert conversion.target == parameter.type, (
                    f"a conversion to {conversion.target.name}"
                    f" for a parameter {parameter.type.name}"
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
    """The signature for a call whose arguments have these element types,
    among those with as many parameters as there are arguments (`-` has
    signatures of one and of two). A signature fits when each argument is
    its parameter's type or converts to it by one conversion declared
    implicit; chains are not followed. Of those that fit, the one needing
    the fewest conversions in total is chosen, so an exact match wins;
    several with the fewest are a tie."""
    candidates = [
        signature for signature in signatures if len(signature.parameters) == len(arguments)
    ]
    assert candidates, f"no signature takes {len(arguments)} argument(s)"
    fits: list[SignatureChoice[Declarer, Apply]] = []
    for signature in candidates:
        conversions: list[Conversion | None] = []
        for argument, parameter in zip(arguments, signature.parameters, strict=True):
            if argument == parameter.type:
                conversions.append(None)
            elif (
                conversion := type_catalog.implicit_conversion(argument, parameter.type)
            ) is not None:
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
    owner: str,
    signatures: tuple[Signature[Declarer, Apply], ...],
    *,
    minimum: int,
    maximum: int | None = None,
) -> None:
    """Each signature has at least `minimum` parameters, and at most `maximum`
    where there is one, and no two have the same parameters."""
    for signature in signatures:
        count = len(signature.parameters)
        assert count >= minimum, (
            f"{owner}: signature {signature.parameter_types} takes {count} parameter(s),"
            f" fewer than {minimum}"
        )
        if maximum is not None:
            assert count <= maximum, (
                f"{owner}: signature {signature.parameter_types} takes {count} parameter(s),"
                f" more than {maximum}"
            )
    parameters = [signature.parameter_types for signature in signatures]
    assert len(parameters) == len(set(parameters)), f"{owner}: a signature is declared twice"


def positional_count(parameters: tuple[Parameter[Any], ...]) -> int:
    """The number of arguments a call gives by position: how a call picks
    which of a function's parameter lists it binds to."""
    return sum(parameter.passed_by is PassedBy.POSITION for parameter in parameters)
