"""NQL types: an element at a cardinality, and comparing and composing them."""

from __future__ import annotations

from collections.abc import Callable, Sequence
from dataclasses import dataclass, field

from nql.types.cardinality import (
    Alignment,
    Axis,
    Cardinality,
    Minted,
    same_cardinality,
)
from nql.types.element import ElementType, FieldDef, PrimitiveType, StructType


@dataclass(frozen=True)
class NqlType:
    """An element type at a cardinality. `optional` says whether the element
    may be null; whether a list may be null is its axis's (`Axis.optional`).
    `list(int?)` is `NqlType(default_catalog.INT, (Axis(A, optional=False),),
    optional=True)`, and `list(int)?` is `NqlType(default_catalog.INT,
    (Axis(A, optional=True),), optional=False)`. In `nql/`, compare
    alignments, axes, cardinalities and types with `same_alignment`,
    `same_axis`, `same_cardinality`, `same_element` and `same_type`, so that
    what makes two alignments the same is decided in one place."""

    element: ElementType
    cardinality: Cardinality = ()
    optional: bool = field(kw_only=True)


def struct_element(t: NqlType) -> StructType:
    """The element of `t`, which must be a struct."""
    assert isinstance(t.element, StructType)
    return t.element


# --- Walking types -----------------------------------------------------------


@dataclass(frozen=True)
class Place:
    """Where a walk is in the types it walks: `types` holds the type at this
    place in each, the types the walk started from or one struct field's.
    `name` is the field's (the walk's `name` at the start), and
    `lists_above` counts the axes of the first type's enclosing types on
    the path here (0 at the start)."""

    types: tuple[NqlType, ...]
    name: str
    lists_above: int

    @property
    def type(self) -> NqlType:
        """The type here, in a walk of one type."""
        (only,) = self.types
        return only


# A struct's results, one per field, by field name in order.
type Fields[R] = tuple[tuple[str, R], ...]

# What a walk gives `leave` for the elements at a place: the first type's
# primitive, or the struct fields' results.
type WalkedElement[R] = PrimitiveType | Fields[R]


class ShapesDiffer(Exception):
    """Types walked together differ in shape: at some place, some elements
    are structs and some are not, or the structs' field names differ."""


def walk_types[R](
    types: Sequence[NqlType],
    leave: Callable[[Place, WalkedElement[R]], R],
    *,
    enter: Callable[[Place], None] = lambda _place: None,
    name: str = "",
) -> R:
    """Walks `types` together, depth first, and gives `leave`'s result at
    the start. At each place it calls `enter`, walks each struct field's
    place in order, then calls `leave` with their results, or with the
    primitive where the elements are not structs. Raises ShapesDiffer where
    the types differ in shape."""
    return _walk_place(Place(tuple(types), name, 0), leave, enter)


def _walk_place[R](
    place: Place, leave: Callable[[Place, WalkedElement[R]], R], enter: Callable[[Place], None]
) -> R:
    enter(place)
    # The primitive, if no element here is a struct.
    structs = [t.element for t in place.types if isinstance(t.element, StructType)]
    if not structs:
        first = place.types[0].element
        assert isinstance(first, PrimitiveType)
        return leave(place, first)
    # Otherwise every element is a struct with the same field names.
    if len(structs) != len(place.types):
        raise ShapesDiffer
    names = [f.name for f in structs[0].fields]
    for struct in structs[1:]:
        if [f.name for f in struct.fields] != names:
            raise ShapesDiffer
    # Each field's place, under this place's lists.
    lists_above = place.lists_above + len(place.types[0].cardinality)
    fields = tuple(
        (
            field_name,
            _walk_place(
                Place(
                    tuple(struct.fields[index].field_type for struct in structs),
                    field_name,
                    lists_above,
                ),
                leave,
                enter,
            ),
        )
        for index, field_name in enumerate(names)
    )
    return leave(place, fields)


def rebuilt_element(element: WalkedElement[NqlType]) -> ElementType:
    """The element a walk that rebuilds types gives: the primitive, or a
    struct of the fields' rebuilt types."""
    match element:
        case PrimitiveType():
            return element
        case fields:
            return StructType(fields=tuple(FieldDef(name, t) for name, t in fields))


# --- Comparing and composing types ----------------------------------------


def same_element(
    a: ElementType, b: ElementType, *, alignments: bool = True, optional: bool = True
) -> bool:
    """Equal scalars, or structs with the same field names in order and the
    same field types, compared as `same_type` compares them."""
    return same_type(
        NqlType(a, optional=False),
        NqlType(b, optional=False),
        alignments=alignments,
        optional=optional,
    )


def same_type(a: NqlType, b: NqlType, *, alignments: bool = True, optional: bool = True) -> bool:
    """Whether `a` and `b` are the same type: as many list levels, and the same
    element. Without `alignments`, their alignments, struct fields' included,
    may differ; without `optional`, so may whether each list level, the
    element and each struct field are optional."""

    def leave(place: Place, element: WalkedElement[bool]) -> bool:
        x, y = place.types
        # Equal primitives, or struct fields all the same.
        match element:
            case PrimitiveType():
                if x.element != y.element:
                    return False
            case fields:
                if not all(same for _, same in fields):
                    return False
        if not same_cardinality(
            x.cardinality, y.cardinality, alignments=alignments, optional=optional
        ):
            return False
        element_optional_differs = optional and x.optional != y.optional
        return not element_optional_differs

    try:
        return walk_types((a, b), leave)
    except ShapesDiffer:
        return False


def common_type(types: Sequence[NqlType], origin: Minted) -> NqlType | None:
    """The type all of `types` have, or None if there is none: they must be
    the same type apart from alignments and `?`. It is optional wherever one
    of them is (each list level, the element and each struct field's), with
    a fresh alignment minted as `origin` for every axis, those of struct
    fields included."""
    # The types must be alike apart from alignments and `?`.
    first = types[0]
    for other in types[1:]:
        if not same_type(first, other, alignments=False, optional=False):
            return None

    # A fresh alignment per axis, optional where a list there may be null in
    # one of them, and the element optional where one is.
    def leave(place: Place, element: WalkedElement[NqlType]) -> NqlType:
        levels = zip(*(t.cardinality for t in place.types), strict=True)
        cardinality = tuple(
            Axis(Alignment(origin), optional=any(axis.optional for axis in level))
            for level in levels
        )
        return NqlType(
            rebuilt_element(element),
            cardinality,
            optional=any(t.optional for t in place.types),
        )

    return walk_types(types, leave)


def effective_field_type(field_type: NqlType, struct_type: NqlType) -> NqlType:
    """The effective type of a field whose relative type is `field_type`,
    read from a struct of type `struct_type`: the struct's cardinality
    followed by `field_type`'s own. Plain concatenation: no shared leading
    part is absorbed, so an alignment may repeat (`(C, C)`). Reading a field
    of a null struct gives null, so where the struct is optional, so is the
    field's first level: its outermost list, or the field itself. Paired
    with `relative_field_type`, its inverse when the struct is not
    optional."""
    field_cardinality = field_type.cardinality
    element_optional = field_type.optional
    # Reading a field of a null struct gives null: the field's first level,
    # its outermost list or the field itself, becomes optional.
    if struct_type.optional:
        if field_cardinality:
            first, *rest = field_cardinality
            field_cardinality = (Axis(first.alignment, optional=True), *rest)
        else:
            element_optional = True
    return NqlType(
        field_type.element,
        (*struct_type.cardinality, *field_cardinality),
        optional=element_optional,
    )


def relative_field_type(value_type: NqlType, struct_cardinality: Cardinality) -> NqlType:
    """The relative type of a field whose value, computed per row of a struct
    at `struct_cardinality`, has effective type `value_type`: `value_type`
    with `struct_cardinality` stripped from the start of its cardinality.
    Paired with `effective_field_type`, its inverse."""
    depth = len(struct_cardinality)
    assert same_cardinality(value_type.cardinality[:depth], struct_cardinality)
    return NqlType(value_type.element, value_type.cardinality[depth:], optional=value_type.optional)


# --- Optional values ---------------------------------------------------------


def is_optional_at(nql_type: NqlType, depth: int) -> bool:
    """Whether the value `depth` levels in, one per row of a context of
    length `depth`, may be null: the list along axis `depth`, or past the
    last axis the element."""
    assert 0 <= depth <= len(nql_type.cardinality), f"depth {depth} is past {nql_type}"
    if depth == len(nql_type.cardinality):
        return nql_type.optional
    return nql_type.cardinality[depth].optional


def is_optional_from(nql_type: NqlType, depth: int) -> bool:
    """Whether anything `depth` levels in or deeper may be null: a list along
    axis `depth` or a later one, or the element."""
    return nql_type.optional or any(axis.optional for axis in nql_type.cardinality[depth:])


def present_at(nql_type: NqlType, depth: int) -> NqlType:
    """`nql_type` with the value `depth` levels in present: the list along
    axis `depth`, or past the last axis the element, is not optional."""
    assert 0 <= depth <= len(nql_type.cardinality), f"depth {depth} is past {nql_type}"
    if depth == len(nql_type.cardinality):
        return NqlType(nql_type.element, nql_type.cardinality, optional=False)
    axis = nql_type.cardinality[depth]
    cardinality = (
        *nql_type.cardinality[:depth],
        Axis(axis.alignment, optional=False),
        *nql_type.cardinality[depth + 1 :],
    )
    return NqlType(nql_type.element, cardinality, optional=nql_type.optional)
