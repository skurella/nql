"""The alignments in a type."""

from __future__ import annotations

from nql.types.cardinality import Alignment
from nql.types.element import StructType
from nql.types.type import NqlType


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
