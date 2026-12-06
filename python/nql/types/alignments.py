"""The alignments in a type."""

from __future__ import annotations

from nql.types import walk
from nql.types.cardinality import Alignment
from nql.types.type import NqlType


def alignments_of(nql_type: NqlType) -> list[Alignment]:
    """Every alignment in `nql_type`: its axes', then those of its struct
    fields' types, recursively."""
    alignments: list[Alignment] = []

    def enter(place: walk.Place) -> None:
        alignments.extend(axis.alignment for axis in place.type.cardinality)

    walk.types((nql_type,), lambda _place, _element: None, enter=enter)
    return alignments
