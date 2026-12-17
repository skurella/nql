"""Signatures: an operator or aggregate declared for one list of parameter
type patterns, and the choice of the signature for a call. An LQP node holds
the call signature the LQP builder chose, which names the operator or
aggregate that declares it."""

from dataclasses import dataclass, field
from enum import Enum
from typing import Any

from nql.functions.patterns import (
    ResultPattern,
    TypePattern,
    apply_substitution,
    converted_type,
    match,
    variables_of,
)
from nql.types.catalog import Conversion, TypeCatalog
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
    signature's parameter has the type pattern it takes as its `type`. A
    parameter of a `ParameterList` has no type: its `type` is `None`."""

    name: str
    type: Type
    passed_by: PassedBy
    default: Default | None
    example: str | None

    def __post_init__(self) -> None:
        if self.passed_by is PassedBy.POSITION:
            assert self.default is None, f"parameter {self.name!r} is positional and has a default"


def positional_parameter[Type](name: str, type: Type) -> Parameter[Type]:
    """A parameter passed by position, of the type `type`."""
    return Parameter(name=name, type=type, passed_by=PassedBy.POSITION, default=None, example=None)


def named_parameter(name: str, default: Default, example: str) -> Parameter[None]:
    """A parameter passed by name, with no type, which takes `default` when
    a call leaves it out; `example` is an argument that would do."""
    return Parameter(
        name=name, type=None, passed_by=PassedBy.NAME, default=default, example=example
    )


def positional_parameter_count(parameters: tuple[Parameter[Any], ...]) -> int:
    """The number of `parameters` a call passes by position."""
    return sum(parameter.passed_by is PassedBy.POSITION for parameter in parameters)


@dataclass(frozen=True)
class ParameterList:
    """The parameters of a function, which a call binds: each has a name,
    each name once; those passed by position come before those passed by
    name, and each passed by name has a default, which a call that leaves it
    out takes. A variable is in one parameter only. A parameter whose `type`
    is None takes any argument and is checked by the function's `build`, as
    `group`'s `by:` and `into:` are."""

    parameters: tuple[Parameter[TypePattern | None], ...]

    def __post_init__(self) -> None:
        names = tuple(parameter.name for parameter in self.parameters)
        assert len(set(names)) == len(names), f"parameter names {names} repeat a name"

        # Those passed by position come first.
        positional = tuple(p for p in self.parameters if p.passed_by is PassedBy.POSITION)
        named = tuple(p for p in self.parameters if p.passed_by is PassedBy.NAME)
        if self.parameters != (*positional, *named):
            after_named = self.parameters[self.parameters.index(named[0]) :]
            late = next(p for p in after_named if p.passed_by is PassedBy.POSITION)
            raise AssertionError(
                f"parameter {late.name!r} is passed by position after one passed by name"
            )

        # Each passed by name has a default.
        for parameter in named:
            assert parameter.default is not None, (
                f"parameter {parameter.name!r} is passed by name and has no default"
            )

        # A variable is in one parameter only.
        patterns = [p.type for p in self.parameters if p.type is not None]
        variables = [variable for pattern in patterns for variable in variables_of(pattern)]
        assert len(set(variables)) == len(variables), f"parameters {names} repeat a variable"

    @property
    def positional_count(self) -> int:
        """The number of parameters a call passes by position."""
        return sum(parameter.passed_by is PassedBy.POSITION for parameter in self.parameters)


@dataclass(frozen=True)
class Signature[Declarer, Apply, Pattern: TypePattern, Result: ResultPattern](ParameterList):
    """An operator or aggregate declared for one list of parameter type
    patterns: the pattern of each parameter (for an aggregate, of the list it
    folds), the result's pattern, and the implementation. A result is a
    primitive, an optional one or a variable of the parameters; a list pattern
    would need an alignment of its own. `Pattern` and `Result` are the kinds of pattern
    the declarer allows: a scalar function's are primitives. For a binary
    operator the parameters are `left` and `right`; for an aggregate, its
    operand. Every parameter has a pattern and is passed by position.

    `declared_by` is the operator or aggregate that declares the signature,
    which binds it when it is built (`bind_signatures`), so an LQP node
    holds only the call signature. It is left out of comparison, hashing and
    repr, which would otherwise recurse into the declarer's signatures."""

    parameters: tuple[Parameter[Pattern], ...]
    result: Result
    apply: Apply
    declared_by: Declarer = field(init=False, compare=False, repr=False)

    def __post_init__(self) -> None:
        super().__post_init__()
        for parameter in self.parameters:
            assert parameter.passed_by is PassedBy.POSITION, (
                f"signature parameter {parameter.name!r} is not passed by position"
            )

        # A variable is in one parameter only, and a result's variable is in it.
        parameter_variables = [
            variable for parameter in self.parameters for variable in variables_of(parameter.type)
        ]
        assert len(set(parameter_variables)) == len(parameter_variables), (
            f"signature {self.parameter_patterns} has a variable in more than one parameter"
        )
        for variable in variables_of(self.result):
            assert variable in parameter_variables, (
                f"signature result {self.result} has variable {variable.name} that no parameter has"
            )

    @property
    def parameter_patterns(self) -> tuple[Pattern, ...]:
        """The pattern of each parameter."""
        return tuple(parameter.type for parameter in self.parameters)


@dataclass(frozen=True)
class CallSignature[Declarer, Apply, Pattern: TypePattern, Result: ResultPattern]:
    """A declared signature as one call uses it: per parameter, the type of
    the argument that its pattern matched, after any conversion, with the
    argument's alignments; its `result` is the declared result pattern with
    the substitution those types give. Whether the node's output is optional
    because an operand or the list is null is the node's output type, not
    this. For a scalar function an argument is matched by its element kind
    (`1 + students.cohort` matches `int`); for an aggregate by the list it
    folds per row of the enclosing context.

    The `parameters`, `apply` and `declared_by` are the declared signature's."""

    declared: Signature[Declarer, Apply, Pattern, Result]
    parameter_types: tuple[NqlType, ...]
    result: NqlType = field(init=False, compare=False, repr=False)

    def __post_init__(self) -> None:
        assert hasattr(self.declared, "declared_by"), (
            f"signature {self.declared.parameter_patterns} is declared by no function"
        )

        # The declared patterns match the types exactly: the types are the
        # arguments' after any conversion.
        matched = match(self.declared.parameter_patterns, self.parameter_types, None)
        assert matched is not None, (
            f"declared patterns {self.declared.parameter_patterns}"
            f" do not match the types {self.parameter_types}"
        )
        result = apply_substitution(self.declared.result, matched.substitution)
        object.__setattr__(self, "result", result)

    @property
    def parameters(self) -> tuple[Parameter[Pattern], ...]:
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


def bind_signatures[Declarer](
    declarer: Declarer, signatures: tuple[Signature[Declarer, Any, Any, Any], ...]
) -> None:
    """Binds each of `signatures` to `declarer`, which declares them. A
    signature is declared by one operator or aggregate only."""
    for signature in signatures:
        assert not hasattr(signature, "declared_by"), (
            f"signature {signature.parameter_patterns} is already declared by"
            f" {signature.declared_by}"
        )
        object.__setattr__(signature, "declared_by", declarer)


@dataclass(frozen=True)
class SignatureChoice[Declarer, Apply, Pattern: TypePattern, Result: ResultPattern]:
    """The call signature chosen for a call, and per argument the conversion
    declared implicit that it needs, or None where the argument is the
    parameter's type."""

    signature: CallSignature[Declarer, Apply, Pattern, Result]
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

    # No signature's patterns match the arguments, as they are or converted.
    NONE_MATCHES = "none_matches"
    # Several match them with the same, fewest, conversions.
    TIE = "tie"


def choose_signature[Declarer, Apply, Pattern: TypePattern, Result: ResultPattern](
    signatures: tuple[Signature[Declarer, Apply, Pattern, Result], ...],
    arguments: tuple[NqlType, ...],
    type_catalog: TypeCatalog,
) -> SignatureChoice[Declarer, Apply, Pattern, Result] | NoSignature:
    """The call signature for a call whose arguments have these types,
    among the signatures with as many parameters as there are arguments (`-`
    has signatures of one and of two). A signature matches when `match`
    matches its patterns to the arguments, with at most one conversion
    declared implicit for each; chains are not followed. Of those that match,
    the one needing the fewest conversions in total is chosen, so an exact
    match wins; several with the fewest are a tie."""
    candidates = [
        signature for signature in signatures if len(signature.parameters) == len(arguments)
    ]
    assert candidates, f"no signature takes {len(arguments)} argument(s)"
    matching: list[SignatureChoice[Declarer, Apply, Pattern, Result]] = []
    for signature in candidates:
        matched = match(signature.parameter_patterns, arguments, type_catalog)
        if matched is None:
            continue
        parameter_types = tuple(
            argument if conversion is None else converted_type(argument, conversion)
            for argument, conversion in zip(arguments, matched.conversions, strict=True)
        )
        call_signature = CallSignature(declared=signature, parameter_types=parameter_types)
        matching.append(SignatureChoice(call_signature, matched.conversions))
    if not matching:
        return NoSignature.NONE_MATCHES

    def conversion_count(choice: SignatureChoice[Declarer, Apply, Pattern, Result]) -> int:
        return sum(conversion is not None for conversion in choice.conversions)

    fewest = min(conversion_count(choice) for choice in matching)
    best = [choice for choice in matching if conversion_count(choice) == fewest]
    if len(best) > 1:
        return NoSignature.TIE
    return best[0]


def check_signatures(
    owner: str,
    signatures: tuple[Signature[Any, Any, Any, Any], ...],
    *,
    minimum: int,
    maximum: int | None = None,
) -> None:
    """There is a signature, each has at least `minimum` parameters, and at
    most `maximum` where there is one, no two have the same parameters, and
    signatures with as many parameters name them alike."""
    assert signatures, f"{owner}: no signature"
    for signature in signatures:
        count = len(signature.parameters)
        assert count >= minimum, (
            f"{owner}: signature {signature.parameter_patterns} takes {count} parameter(s),"
            f" fewer than {minimum}"
        )
        if maximum is not None:
            assert count <= maximum, (
                f"{owner}: signature {signature.parameter_patterns} takes {count} parameter(s),"
                f" more than {maximum}"
            )
    parameters = [signature.parameter_patterns for signature in signatures]
    assert len(parameters) == len(set(parameters)), f"{owner}: a signature is declared twice"

    # Signatures with as many parameters name them alike, so a call binds the
    # same parameters whichever of them it ends up with.
    names_by_count: dict[int, tuple[str, ...]] = {}
    for signature in signatures:
        names = tuple(parameter.name for parameter in signature.parameters)
        first = names_by_count.setdefault(len(names), names)
        assert first == names, (
            f"{owner}: signatures with {len(names)} parameter(s) name them differently"
        )
