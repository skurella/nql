"""Signatures: an operator or aggregate declared for one list of parameter
element types, and the choice of the signature for a call. An LQP node
holds the signature the LQP builder chose, which names the operator or
aggregate that declares it."""

from dataclasses import dataclass, field
from enum import Enum

from nql.types.catalog import Conversion, TypeCatalog
from nql.types.element import ElementType, PrimitiveType


@dataclass(frozen=True)
class Signature[Declarer, Apply]:
    """An operator or aggregate declared for one list of parameter element
    types: the element type of each parameter (for an aggregate, of one
    element of the list it folds), the result's element type, and the
    implementation. Whether the result is optional is decided as for any
    call of it: an operand that is null, `min` of an empty list.
    `parameter_names` names each parameter, each name once: `left` and
    `right` for a binary operator; for an aggregate, the name of its operand.

    `declared_by` is the operator or aggregate that declares the signature,
    which binds it when it is built (`bind_signatures`), so an LQP node
    holds only the signature. It is left out of comparison, hashing and
    repr, which would otherwise recurse into the declarer's signatures."""

    parameters: tuple[PrimitiveType, ...]
    result: PrimitiveType
    apply: Apply
    parameter_names: tuple[str, ...] = field(kw_only=True)
    declared_by: Declarer = field(init=False, compare=False, repr=False)

    def __post_init__(self) -> None:
        assert len(self.parameter_names) == len(self.parameters), (
            f"parameter names {self.parameter_names} for parameters {self.parameters}"
        )
        assert len(set(self.parameter_names)) == len(self.parameter_names), (
            f"parameter names {self.parameter_names} repeat a name"
        )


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
    owner: str, signatures: tuple[Signature[Declarer, Apply], ...], arities: frozenset[int]
) -> None:
    """Each signature has a number of parameters in `arities`, and no two
    have the same parameters."""
    for signature in signatures:
        assert len(signature.parameters) in arities, (
            f"{owner}: signature {signature.parameters} takes"
            f" {len(signature.parameters)} parameter(s), not one of {sorted(arities)}"
        )
    parameters = [signature.parameters for signature in signatures]
    assert len(parameters) == len(set(parameters)), f"{owner}: a signature is declared twice"
