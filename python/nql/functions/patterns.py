"""Type patterns: the types a kernel function declares for its parameters and
result. A pattern is a type of the language without alignments that may hold
type variables, and `match` finds how an argument's type matches one."""

from __future__ import annotations

from collections.abc import Mapping
from dataclasses import dataclass
from enum import Enum

from nql.types.catalog import Conversion, TypeCatalog
from nql.types.element import ListType, PrimitiveType, StructType
from nql.types.type import NqlType


@dataclass(frozen=True)
class OptionalPattern:
    """`int?`: the result pattern of a primitive with a `?`. A bare
    `PrimitiveType` is itself the pattern of that primitive without one."""

    primitive: PrimitiveType


@dataclass(frozen=True)
class ListPattern:
    """`list(item)`. It is not optional: no declaration needs `list(item)?`."""

    item: TypePattern


@dataclass(frozen=True)
class TypeVariable:
    """`T`: stands for one whole type that each call decides, `?` included."""

    name: str


# A parameter has no `?` in its pattern: a variable takes one where an argument
# has it.
type TypePattern = PrimitiveType | ListPattern | TypeVariable

# A result is a primitive, an optional one or a variable of the parameters; a list pattern would
# need an alignment of its own.
type ResultPattern = PrimitiveType | OptionalPattern | TypeVariable


@dataclass(frozen=True)
class Match:
    """How the arguments of a call match a function's patterns: the type of
    each variable, and per argument the implicit conversion it needs, or None
    where it needs none."""

    substitution: Mapping[TypeVariable, NqlType]
    conversions: tuple[Conversion | None, ...]


def variables_of(pattern: TypePattern | ResultPattern) -> tuple[TypeVariable, ...]:
    """The variables `pattern` holds."""
    match pattern:
        case PrimitiveType() | OptionalPattern():
            return ()
        case ListPattern(item=item):
            return variables_of(item)
        case TypeVariable():
            return (pattern,)


def match(
    patterns: tuple[TypePattern, ...],
    arguments: tuple[NqlType, ...],
    type_catalog: TypeCatalog | None,
) -> Match | None:
    """How `arguments` match `patterns`, one argument per pattern, or None
    where they do not. The structure agrees exactly, apart from alignments: a
    list pattern matches a list that is not optional, a primitive the same
    primitive without `?`. A variable takes the whole type it meets, `?` and
    alignments included, and is never converted. Where the pattern has a
    primitive and the argument a different one at the same place, the
    argument matches if `type_catalog` declares an implicit conversion between
    them; with `type_catalog` None, none is declared, so the types match the
    patterns as they are. A variable is in one pattern only."""
    assert len(patterns) == len(arguments), (
        f"{len(arguments)} arguments for {len(patterns)} patterns"
    )
    substitution: dict[TypeVariable, NqlType] = {}
    conversions: list[Conversion | None] = []
    for pattern, argument in zip(patterns, arguments, strict=True):
        needed = _match_one(pattern, argument, type_catalog, substitution)
        if needed is _NoMatch.NO_MATCH:
            return None
        conversions.append(needed)
    return Match(substitution, tuple(conversions))


class _NoMatch(Enum):
    """The argument does not match the pattern."""

    NO_MATCH = "no_match"


def _match_one(
    pattern: TypePattern,
    argument: NqlType,
    type_catalog: TypeCatalog | None,
    substitution: dict[TypeVariable, NqlType],
) -> Conversion | None | _NoMatch:
    """The conversion `argument` needs to match `pattern`, None where it
    needs none, or `_NoMatch.NO_MATCH`. A pattern holds one primitive at
    most, so one conversion at most. It adds the types of the variables it
    meets to `substitution`."""
    match pattern:
        case TypeVariable():
            substitution[pattern] = argument
            return None
        case ListPattern(item=item):
            if argument.optional:
                return _NoMatch.NO_MATCH
            match argument.kind:
                case ListType(item=argument_item):
                    return _match_one(item, argument_item, type_catalog, substitution)
                case _:
                    return _NoMatch.NO_MATCH
        case PrimitiveType():
            return _match_primitive(pattern, argument, type_catalog)


def _match_primitive(
    primitive: PrimitiveType,
    argument: NqlType,
    type_catalog: TypeCatalog | None,
) -> Conversion | None | _NoMatch:
    """The conversion `argument` needs to be `primitive`, None where it needs
    none, or `_NoMatch.NO_MATCH`."""
    if argument.optional:
        return _NoMatch.NO_MATCH
    match argument.kind:
        case PrimitiveType() as kind:
            if kind == primitive:
                return None
            if type_catalog is None:
                return _NoMatch.NO_MATCH
            conversion = type_catalog.implicit_conversion(kind, primitive)
            return _NoMatch.NO_MATCH if conversion is None else conversion
        case _:
            return _NoMatch.NO_MATCH


def converted_type(argument: NqlType, conversion: Conversion) -> NqlType:
    """`argument` with the primitive under its list levels converted by
    `conversion`: `list(int)` by a conversion to `float` is `list(float)`,
    with the alignments it had."""
    match argument.kind:
        case ListType(alignment=alignment, item=item):
            return NqlType(
                ListType(alignment, converted_type(item, conversion)), optional=argument.optional
            )
        case PrimitiveType():
            return NqlType(conversion.target, optional=argument.optional)
        case StructType():
            raise AssertionError(f"a conversion of the struct {argument}")


def apply_substitution(
    pattern: ResultPattern, substitution: Mapping[TypeVariable, NqlType]
) -> NqlType:
    """The type `pattern`, a result pattern, gives where its variable is
    replaced by its type in `substitution`, alignments included."""
    match pattern:
        case PrimitiveType():
            return NqlType(pattern, optional=False)
        case OptionalPattern(primitive=primitive):
            return NqlType(primitive, optional=True)
        case TypeVariable():
            return substitution[pattern]
