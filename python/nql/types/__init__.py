from __future__ import annotations

from dataclasses import dataclass, field

from nql.types.cardinality import Alignment, Axis, Cardinality, same_cardinality, union_all

# --- Comparing and composing types ----------------------------------------


def same_element(a: ElementType, b: ElementType) -> bool:
    """Equal scalars, or structs with the same field names in order and the
    same field types."""
    match a, b:
        case StructType(fields=a_fields), StructType(fields=b_fields):
            return len(a_fields) == len(b_fields) and all(
                x.name == y.name and same_type(x.field_type, y.field_type)
                for x, y in zip(a_fields, b_fields, strict=True)
            )
        case _:
            return a == b


def same_type(a: NqlType, b: NqlType) -> bool:
    return (
        same_element(a.element, b.element)
        and same_cardinality(a.cardinality, b.cardinality)
        and a.optional == b.optional
    )


def unify(kept: NqlType, absorbed: NqlType) -> None:
    """Unions the alignments of two types of the same shape position by
    position, in their cardinalities and their struct fields' types: what a
    rewrite does once it proves two nodes give the same value. Every check
    is made before any alignment is unioned."""
    union_all(_alignment_pairs(kept, absorbed))


def _alignment_pairs(kept: NqlType, absorbed: NqlType) -> list[tuple[Alignment, Alignment]]:
    """The alignments of two types of the same shape, paired by position.
    The same value has the same nullability, so each pair of axes, and the
    two elements, must agree on `optional`."""
    assert len(kept.cardinality) == len(absorbed.cardinality), (
        f"cannot unify cardinalities of {len(kept.cardinality)} and "
        f"{len(absorbed.cardinality)} axes"
    )
    assert kept.optional == absorbed.optional, "cannot unify an optional and a required element"
    pairs: list[tuple[Alignment, Alignment]] = []
    for kept_axis, absorbed_axis in zip(kept.cardinality, absorbed.cardinality, strict=True):
        assert kept_axis.optional == absorbed_axis.optional, (
            "cannot unify an optional and a required axis"
        )
        pairs.append((kept_axis.alignment, absorbed_axis.alignment))
    match kept.element, absorbed.element:
        case StructType(fields=kept_fields), StructType(fields=absorbed_fields):
            assert [f.name for f in kept_fields] == [f.name for f in absorbed_fields], (
                "cannot unify structs with different fields"
            )
            for kept_field, absorbed_field in zip(kept_fields, absorbed_fields, strict=True):
                pairs += _alignment_pairs(kept_field.field_type, absorbed_field.field_type)
        case _:
            assert kept.element == absorbed.element, "cannot unify different element types"
    return pairs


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


# --- Scalar types -----------------------------------------------------------


@dataclass(frozen=True)
class IntType:
    pass


@dataclass(frozen=True)
class TextType:
    pass


@dataclass(frozen=True)
class FloatType:
    pass


@dataclass(frozen=True)
class BoolType:
    pass


@dataclass(frozen=True)
class TimestampType:
    pass


type ScalarType = IntType | TextType | FloatType | BoolType | TimestampType


# --- Composite types --------------------------------------------------------


@dataclass(frozen=True)
class FieldDef:
    name: str
    field_type: NqlType


@dataclass(frozen=True)
class StructType:
    fields: tuple[FieldDef, ...]

    def has_field(self, name: str) -> bool:
        return any(f.name == name for f in self.fields)

    def get_field(self, name: str) -> FieldDef:
        for f in self.fields:
            if f.name == name:
                return f
        raise KeyError(name)


type ElementType = ScalarType | StructType


@dataclass(frozen=True)
class NqlType:
    """An element type at a cardinality. `optional` says whether the element
    may be null; whether a list may be null is its axis's (`Axis.optional`).
    `list(int?)` is `NqlType(IntType(), (Axis(A, optional=False),),
    optional=True)`, and `list(int)?` is `NqlType(IntType(),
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
