"""The alignments in a type."""

from __future__ import annotations

from nql.types import walk
from nql.types.cardinality import Alignment
from nql.types.type import NqlType


def alignments_of(nql_type: NqlType) -> list[Alignment]:
    """Every alignment in `nql_type`: its axes', then those of its struct
    fields' types, recursively."""

    def leave(here: NqlType, fields: dict[str, list[Alignment]]) -> list[Alignment]:
        own = [axis.alignment for axis in here.cardinality]
        return [*own, *(alignment for found in fields.values() for alignment in found)]

    return walk.type(nql_type, leave)
