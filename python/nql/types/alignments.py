"""The alignments in a type (docs/implementation/alignments.md)."""

from __future__ import annotations

from nql.types import walk
from nql.types.cardinality import Alignment, Axis, Minted
from nql.types.type import NqlType


def alignments_of(nql_type: NqlType) -> list[Alignment]:
    """Every alignment in `nql_type`: its axes', then those of its struct
    fields' types, recursively."""

    def leave(here: NqlType, fields: dict[str, list[Alignment]]) -> list[Alignment]:
        own = [axis.alignment for axis in here.cardinality]
        return [*own, *(alignment for found in fields.values() for alignment in found)]

    return walk.type(nql_type, leave)


def first_lists(nql_type: NqlType) -> list[NqlType]:
    """The first list on each path into `nql_type`, in field order:
    `nql_type` itself when it is a list, otherwise those of its struct
    fields' types, through struct fields that are not lists. The lists
    inside a first list are not first lists."""

    def leave(here: NqlType, fields: dict[str, list[NqlType]]) -> list[NqlType]:
        match here.cardinality:
            case ():
                # Not a list: its first lists are those its fields hold.
                return [first for found in fields.values() for first in found]
            case _:
                # A list: it is the first list on its path.
                return [here]

    return walk.type(nql_type, leave)


def with_fresh_first_lists(nql_type: NqlType, origin: Minted) -> NqlType:
    """`nql_type` with a fresh alignment, minted as `origin`, for each of
    its first lists (`first_lists`): one per alignment those lists had, so
    first lists that shared an alignment share the fresh one, and others
    get different ones. What is inside a first list keeps its alignments."""
    fresh: dict[Alignment, Alignment] = {}

    def replace(here: NqlType) -> NqlType | None:
        match here.cardinality:
            case (first, *rest):
                # A first list: a fresh alignment, one per alignment it had.
                if first.alignment not in fresh:
                    fresh[first.alignment] = Alignment(origin)
                axis = Axis(
                    fresh[first.alignment],
                    optional=first.optional,
                    descending=first.descending,
                )
                return NqlType(here.element, (axis, *rest), optional=here.optional)
            case _:
                # Not a list: rebuilt from its fields.
                return None

    return walk.rewrite(nql_type, replace)
