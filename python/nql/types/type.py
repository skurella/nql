"""NQL types: a primitive, a struct or a list, and whether it may be null;
comparing and composing them."""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass, field

from nql.types.cardinality import (
    Alignment,
    Axis,
    Cardinality,
    Minted,
    same_alignment,
    same_cardinality,
)
from nql.types.element import ElementType, FieldDef, Kind, ListType, PrimitiveType, StructType


@dataclass(frozen=True)
class NqlType:
    """A type: a primitive, a struct or a list (`kind`), and whether a value
    of it may be null. List types nest as struct types do: `list(int?)` is
    `NqlType(ListType(A, NqlType(INT, optional=True)), optional=False)`, and
    `list(int)?` is `NqlType(ListType(A, NqlType(INT, optional=False)),
    optional=True)`. In `nql/`, compare alignments, axes, cardinalities and
    types with `same_alignment`, `same_axis`, `same_cardinality`,
    `same_kind` and `same_type`, so that what makes two alignments the same
    is decided in one place."""

    kind: Kind
    optional: bool = field(kw_only=True)


def struct_element(t: NqlType) -> StructType:
    """The struct under all of `t`'s outer list levels, which must be one."""
    kind = element_kind(t)
    assert isinstance(kind, StructType)
    return kind


# --- The axis view ----------------------------------------------------------


def cardinality_of(nql_type: NqlType) -> Cardinality:
    """The axes of `nql_type`'s outer list levels, outermost first."""
    axes: list[Axis] = []
    here = nql_type
    while isinstance(here.kind, ListType):
        axes.append(Axis(here.kind.alignment, optional=here.optional))
        here = here.kind.element
    return tuple(axes)


def element_of(nql_type: NqlType) -> NqlType:
    """`nql_type` under all its outer list levels: not a list."""
    here = nql_type
    while isinstance(here.kind, ListType):
        here = here.kind.element
    return here


def element_kind(nql_type: NqlType) -> ElementType:
    """The primitive or struct under all of `nql_type`'s outer list levels."""
    here = nql_type
    while True:
        match here.kind:
            case ListType(element=element):
                here = element
            case PrimitiveType() | StructType() as kind:
                return kind


def strip(nql_type: NqlType, depth: int) -> NqlType:
    """`nql_type` under its first `depth` list levels; it has at least
    `depth`."""
    assert depth >= 0, f"depth {depth} is negative"
    here = nql_type
    for _ in range(depth):
        assert isinstance(here.kind, ListType), f"depth {depth} is past {nql_type}"
        here = here.kind.element
    return here


def wrap(nql_type: NqlType, cardinality: Cardinality) -> NqlType:
    """`nql_type` inside one list level per axis of `cardinality`, outermost
    first: `strip`'s inverse."""
    here = nql_type
    for axis in reversed(cardinality):
        here = NqlType(ListType(axis.alignment, here), optional=axis.optional)
    return here


# --- Comparing and composing types ----------------------------------------


def same_kind(a: Kind, b: Kind, *, alignments: bool = True, optional: bool = True) -> bool:
    """Lists with the same alignment and element type, structs with the same
    field names in order and field types, or the same primitive. Types are
    compared as `same_type` compares them."""
    match a, b:
        case ListType(alignment=a_alignment, element=a_element), ListType(
            alignment=b_alignment, element=b_element
        ):
            if alignments and not same_alignment(a_alignment, b_alignment):
                return False
            return same_type(a_element, b_element, alignments=alignments, optional=optional)
        case StructType(fields=a_fields), StructType(fields=b_fields):
            if len(a_fields) != len(b_fields):
                return False
            return all(
                _same_field(x, y, alignments=alignments, optional=optional)
                for x, y in zip(a_fields, b_fields, strict=True)
            )
        case PrimitiveType(), PrimitiveType():
            return a == b
        case _:
            return False


def _same_field(a: FieldDef, b: FieldDef, *, alignments: bool, optional: bool) -> bool:
    if a.name != b.name:
        return False
    return same_type(a.field_type, b.field_type, alignments=alignments, optional=optional)


def same_type(a: NqlType, b: NqlType, *, alignments: bool = True, optional: bool = True) -> bool:
    """Whether `a` and `b` are the same type. Without `alignments`, their
    alignments, at every level, may differ; without `optional`, so may
    whether each level is optional."""
    if optional and a.optional != b.optional:
        return False
    return same_kind(a.kind, b.kind, alignments=alignments, optional=optional)


def common_type(types: Sequence[NqlType], origin: Minted) -> NqlType | None:
    """The type all of `types` have, or None if there is none: they must be
    the same type apart from alignments and `?`. It is optional at each
    level where one of them is, with a fresh alignment minted as `origin`
    for every list, those of struct fields included."""
    first = types[0]
    for other in types[1:]:
        if not same_type(first, other, alignments=False, optional=False):
            return None
    return _common_type(types, origin)


def _common_type(types: Sequence[NqlType], origin: Minted) -> NqlType:
    """`common_type` of types that are alike apart from alignments and `?`."""
    common_kind = _common_kind([t.kind for t in types], origin)
    return NqlType(common_kind, optional=any(t.optional for t in types))


def _common_kind(kinds: Sequence[Kind], origin: Minted) -> Kind:
    """The common kind of kinds that are alike apart from alignments and
    `?`: a list with a fresh alignment, or a struct, of the common types."""
    match kinds[0]:
        case ListType():
            # A fresh alignment, then the elements' common type.
            elements = [kind.element for kind in kinds if isinstance(kind, ListType)]
            return ListType(Alignment(origin), _common_type(elements, origin))
        case StructType(fields=fields):
            # Each field's common type.
            structs = [kind for kind in kinds if isinstance(kind, StructType)]
            return StructType(
                fields=tuple(
                    FieldDef(
                        field_def.name,
                        _common_type([s.fields[index].field_type for s in structs], origin),
                    )
                    for index, field_def in enumerate(fields)
                )
            )
        case primitive:
            return primitive


def effective_field_type(field_type: NqlType, struct_type: NqlType) -> NqlType:
    """The effective type of a field of type `field_type` read from
    `struct_type`, a struct under list levels: the field's type under those
    levels. No shared leading part is absorbed, so an alignment may repeat
    (`(C, C)`). Reading a field of a null struct gives null, so where the
    struct is optional, so is the field. Paired with `relative_field_type`,
    its inverse when the struct is not optional."""
    struct = element_of(struct_type)
    read = NqlType(field_type.kind, optional=field_type.optional or struct.optional)
    return wrap(cardinality_of(struct_type), read)


def relative_field_type(value_type: NqlType, struct_cardinality: Cardinality) -> NqlType:
    """The type of a field whose value, computed per row of a struct at
    `struct_cardinality`, has effective type `value_type`: `value_type`
    under the list levels of `struct_cardinality`. Paired with
    `effective_field_type`, its inverse."""
    depth = len(struct_cardinality)
    assert same_cardinality(cardinality_of(value_type)[:depth], struct_cardinality)
    return strip(value_type, depth)


# --- Optional values ---------------------------------------------------------


def is_optional_at(nql_type: NqlType, depth: int) -> bool:
    """Whether the value `depth` levels in, one per row of a context of
    length `depth`, may be null: the list along axis `depth`, or past the
    last axis the element."""
    return strip(nql_type, depth).optional


def is_optional_from(nql_type: NqlType, depth: int) -> bool:
    """Whether anything `depth` levels in or deeper may be null: a list along
    axis `depth` or a later one, or the element. Struct fields are not
    entered."""
    here = strip(nql_type, depth)
    if any(axis.optional for axis in cardinality_of(here)):
        return True
    return element_of(here).optional


def present_at(nql_type: NqlType, depth: int) -> NqlType:
    """`nql_type` with the value `depth` levels in present: the list along
    axis `depth`, or past the last axis the element, is not optional."""
    here = strip(nql_type, depth)
    return wrap(cardinality_of(nql_type)[:depth], NqlType(here.kind, optional=False))
