"""Alignments in a type, and types with fresh alignments."""

from __future__ import annotations

from collections.abc import Sequence

from nql.types.cardinality import Alignment, Axis, Minted
from nql.types.element import ElementType, FieldDef, StructType
from nql.types.type import NqlType, struct_element


def common_type(types: Sequence[NqlType], origin: Minted) -> NqlType:
    """The common type of `types`, which have the same shape: optional
    wherever one of them is (each list level, the element and each struct
    field's), with a fresh alignment minted as `origin` for every axis,
    those of struct fields included."""
    first = types[0]
    cardinality = tuple(
        Axis(Alignment(origin), optional=any(t.cardinality[level].optional for t in types))
        for level in range(len(first.cardinality))
    )
    element: ElementType
    match first.element:
        case StructType(fields=fields):
            element = StructType(
                fields=tuple(
                    FieldDef(
                        field_def.name,
                        common_type(
                            [struct_element(t).fields[index].field_type for t in types], origin
                        ),
                    )
                    for index, field_def in enumerate(fields)
                )
            )
        case primitive:
            element = primitive
    return NqlType(element, cardinality, optional=any(t.optional for t in types))


def alignments_of(nql_type: NqlType) -> list[Alignment]:
    """Every alignment in `nql_type`: its axes', then those of its struct
    fields' types, recursively."""
    alignments = [axis.alignment for axis in nql_type.cardinality]
    match nql_type.element:
        case StructType(fields=fields):
            for field_def in fields:
                alignments.extend(alignments_of(field_def.field_type))
        case _:
            pass
    return alignments
