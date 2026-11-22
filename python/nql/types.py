from __future__ import annotations

from dataclasses import dataclass, replace

# --- Cardinality ------------------------------------------------------------


@dataclass(eq=False)
class Alignment:
    pass


type Cardinality = tuple[Alignment, ...]


def effective_field_type(field_type: NqlType, struct_type: NqlType) -> NqlType:
    """The effective type of a field whose relative type is `field_type`,
    read from a struct of type `struct_type`: the struct's cardinality
    followed by `field_type`'s own. Plain concatenation: no shared leading
    part is absorbed, so an alignment may repeat (`(C, C)`). The field is
    optional where the struct is (reading a field of a null struct gives
    null) or where the field itself is. Paired with `relative_field_type`,
    its inverse when the struct is not optional."""
    struct_cardinality = struct_type.cardinality
    struct_optional = struct_type.optional
    optional = (
        *struct_optional[:-1],
        struct_optional[-1] or field_type.optional[0],
        *field_type.optional[1:],
    )
    if not struct_cardinality and optional == field_type.optional:
        return field_type
    return NqlType(field_type.element, struct_cardinality + field_type.cardinality, optional)


def relative_field_type(value_type: NqlType, struct_cardinality: Cardinality) -> NqlType:
    """The relative type of a field whose value, computed per row of a struct
    at `struct_cardinality`, has effective type `value_type`: `value_type`
    with `struct_cardinality` stripped from the start of its cardinality and
    its optionality. Paired with `effective_field_type`, its inverse."""
    if not struct_cardinality:
        return value_type
    assert value_type.cardinality[: len(struct_cardinality)] == struct_cardinality
    depth = len(struct_cardinality)
    return NqlType(value_type.element, value_type.cardinality[depth:], value_type.optional[depth:])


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
    """A type: an element type at a cardinality, one axis per list level.

    `optional` says, per level, whether a value there may be null: entry 0
    is the whole value, entry `i` an element of axis `i` (the element type
    itself at the last axis). It has one more entry than the cardinality;
    left out, nothing is optional. `list(int)?` is
    `NqlType(IntType(), (A,), (True, False))`, `list(int?)` is
    `NqlType(IntType(), (A,), (False, True))`."""

    element: ElementType
    cardinality: Cardinality = ()
    optional: tuple[bool, ...] = ()

    def __post_init__(self) -> None:
        if not self.optional:
            object.__setattr__(self, "optional", (False,) * (len(self.cardinality) + 1))
        assert len(self.optional) == len(self.cardinality) + 1, (
            f"optional {self.optional} does not have one entry per level of {self.cardinality}"
        )

    def is_optional_at(self, depth: int) -> bool:
        """Whether the value at `depth` levels in, one per row of a context
        of length `depth`, may be null."""
        return self.optional[depth]

    def with_optional_at(self, depth: int, optional: bool) -> NqlType:
        """This type with the value at `depth` levels in optional or not."""
        flags = list(self.optional)
        flags[depth] = optional
        return replace(self, optional=tuple(flags))


def optional_type(nql_type: NqlType) -> NqlType:
    """`T?` for `nql_type` `T`: the whole value may be null."""
    return nql_type.with_optional_at(0, True)


def struct_element(t: NqlType) -> StructType:
    """The element of `t`, which must be a struct."""
    assert isinstance(t.element, StructType)
    return t.element


def same_shape(a: NqlType, b: NqlType) -> bool:
    """Whether `a` and `b` are the same type apart from their alignments."""
    return (
        len(a.cardinality) == len(b.cardinality)
        and a.optional == b.optional
        and same_element_shape(a.element, b.element)
    )


def same_element_shape(a: ElementType, b: ElementType) -> bool:
    """Whether `a` and `b` are the same element type apart from the
    alignments of their fields."""
    match a, b:
        case StructType(fields=a_fields), StructType(fields=b_fields):
            return len(a_fields) == len(b_fields) and all(
                a_field.name == b_field.name and same_shape(a_field.field_type, b_field.field_type)
                for a_field, b_field in zip(a_fields, b_fields, strict=True)
            )
        case _:
            return a == b
