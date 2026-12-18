"""Signatures: an operator or aggregate declared for one list of parameter
element types, and the choice of the signature for a call. An LQP node
holds the call signature the LQP builder chose, which names the operator or
aggregate that declares it."""

from dataclasses import dataclass, field
from enum import Enum
from typing import Any

from nql.types.catalog import Conversion, TypeCatalog
from nql.types.element import PrimitiveType
from nql.types.type import NqlType, element_kind


class PassedBy(Enum):
    """How a call gives a parameter its argument."""

    # By its place among the call's arguments.
    POSITION = "position"
    # By its name, `by: {status}`.
    NAME = "name"


class Default(Enum):
    """The argument a call that leaves out a parameter takes: the LQP builder
    applies `ALL_FIELDS`, and `group` lowers `IT_AS_VALUE` itself."""

    # The whole element, the `{*}` struct: group's `by:` key.
    ALL_FIELDS = "all_fields"
    # The applied-to list as `value`, the `{value: it}` struct: group's `into:`.
    IT_AS_VALUE = "it_as_value"


@dataclass(frozen=True, kw_only=True)
class Parameter[Type]:
    """A parameter of a function: its name, its `type`, how a call passes it
    and, for a parameter passed by name, the argument a call that leaves it
    out takes. `example` is an argument that would do, which an error about
    an invalid argument shows, or None where the declaration gives none. A
    signature's parameter has the element type it takes as its `type`. A
    parameter of a list function has no type: its `type` is `None`."""

    name: str
    type: Type
    passed_by: PassedBy
    default: Default | None
    example: str | None

    def __post_init__(self) -> None:
        if self.passed_by is PassedBy.POSITION:
            assert self.default is None, f"parameter {self.name!r} is positional and has a default"


# One list of parameters a call binds. A list function's have no type.
type ParameterList = tuple[Parameter[PrimitiveType | None], ...]


def positional_parameter[Type](name: str, type: Type) -> Parameter[Type]:
    """A parameter passed by position, of the type `type`."""
    return Parameter(name=name, type=type, passed_by=PassedBy.POSITION, default=None, example=None)


def named_parameter(name: str, default: Default, example: str) -> Parameter[None]:
    """A parameter passed by name, with no type, which takes `default` when
    a call leaves it out; `example` is an argument that would do."""
    return Parameter(
        name=name, type=None, passed_by=PassedBy.NAME, default=default, example=example
    )


def positional_parameter_count(parameters: ParameterList) -> int:
    """The number of `parameters` a call passes by position."""
    return sum(parameter.passed_by is PassedBy.POSITION for parameter in parameters)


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


def _types_of(signature: Signature[Any, Any]) -> tuple[NqlType, ...]:
    """The types of `signature`'s parameters, which are not optional."""
    return tuple(NqlType(primitive, optional=False) for primitive in signature.parameter_types)


@dataclass(frozen=True)
class CallSignature[Declarer, Apply]:
    """A declared signature as one call uses it: per parameter, the type of
    the argument that it took, after any conversion, and the `result` the
    declared signature gives for them. Whether the node's output is optional
    because an operand is null is the node's output type, not this. An
    argument is taken by its element kind (`1 + students.cohort` takes `int`).

    The `parameters`, `apply` and `declared_by` are the declared signature's."""

    declared: Signature[Declarer, Apply]
    parameter_types: tuple[NqlType, ...]
    result: NqlType = field(init=False, compare=False, repr=False)

    def __post_init__(self) -> None:
        assert hasattr(self.declared, "declared_by"), (
            f"signature {self.declared.parameter_types} is declared by no function"
        )
        assert self.parameter_types == _types_of(self.declared), (
            f"declared parameters {self.declared.parameter_types}"
            f" do not take the types {self.parameter_types}"
        )
        object.__setattr__(self, "result", NqlType(self.declared.result, optional=False))

    @property
    def parameters(self) -> tuple[Parameter[PrimitiveType], ...]:
        """The declared signature's parameters."""
        return self.declared.parameters

    @property
    def apply(self) -> Apply:
        """The implementation of the declared signature."""
        return self.declared.apply

    @property
    def declared_by(self) -> Declarer:
        """The operator or aggregate that declares the signature."""
        return self.declared.declared_by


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
    """The call signature chosen for a call, and per argument the conversion
    declared implicit that it needs, or None where the argument's element is
    the parameter's type."""

    signature: CallSignature[Declarer, Apply]
    conversions: tuple[Conversion | None, ...]

    def __post_init__(self) -> None:
        parameter_types = self.signature.parameter_types
        assert len(self.conversions) == len(parameter_types), (
            f"{len(self.conversions)} conversions for parameters {parameter_types}"
        )
        for conversion, parameter_type in zip(self.conversions, parameter_types, strict=True):
            if conversion is not None:
                assert conversion.implicit, "an implicit cast of a conversion not declared implicit"
                target = element_kind(parameter_type)
                assert conversion.target == target, (
                    f"a conversion to {conversion.target.name} for a parameter {parameter_type}"
                )


class NoSignature(Enum):
    """Why no signature is chosen for a call."""

    # No signature takes the arguments, as they are or converted.
    NONE_FITS = "none_fits"
    # Several take them with the same, fewest, conversions.
    TIE = "tie"


def choose_signature[Declarer, Apply](
    signatures: tuple[Signature[Declarer, Apply], ...],
    arguments: tuple[NqlType, ...],
    type_catalog: TypeCatalog,
) -> SignatureChoice[Declarer, Apply] | NoSignature:
    """The call signature for a call whose arguments have these element types
    (not optional, not lists),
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
        for argument_type, parameter in zip(arguments, signature.parameters, strict=True):
            argument = element_kind(argument_type)
            if argument == parameter.type:
                conversions.append(None)
            elif (
                conversion := type_catalog.implicit_conversion(argument, parameter.type)
            ) is not None:
                conversions.append(conversion)
            else:
                break
        else:
            call_signature = CallSignature(declared=signature, parameter_types=_types_of(signature))
            fits.append(SignatureChoice(call_signature, tuple(conversions)))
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
    """There is a signature, each has at least `minimum` parameters, and at
    most `maximum` where there is one, no two have the same parameters, and
    those with as many parameters name them alike, so a call binds the same
    parameters whichever of them it ends up with."""
    assert signatures, f"{owner}: no signature"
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

    names_by_count: dict[int, tuple[str, ...]] = {}
    for signature in signatures:
        names = tuple(parameter.name for parameter in signature.parameters)
        first = names_by_count.setdefault(len(names), names)
        assert first == names, (
            f"{owner}: signatures with {len(names)} parameter(s) name them differently"
        )
