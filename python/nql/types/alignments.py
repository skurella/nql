"""The alignments in a type: finding them, minting fresh ones and
matching fresh ones (docs/alignment-identity.md)."""

from __future__ import annotations

from nql.types.cardinality import Alignment, Axis, Minted, same_alignment
from nql.types.type import NqlType, Place, WalkedElement, rebuilt_element, walk_types


def alignments_of(nql_type: NqlType) -> list[Alignment]:
    """Every alignment in `nql_type`: its axes', then those of its struct
    fields' types, recursively."""
    alignments: list[Alignment] = []

    def enter(place: Place) -> None:
        alignments.extend(axis.alignment for axis in place.type.cardinality)

    walk_types((nql_type,), lambda _place, _element: None, enter=enter)
    return alignments


def with_fresh_first_lists(value_type: NqlType, minted: Minted) -> NqlType:
    """`value_type` with a fresh alignment, minted as `minted`, for the first
    list on each path into it: its own first axis when it is a list,
    otherwise the first axis of each struct field's type, through struct
    fields that are not lists. Deeper lists keep theirs, and lists that
    shared an alignment share the fresh one. An operator that moves an
    element away from the axis that owns its nested lists mints these
    (docs/alignment-identity.md)."""
    fresh: dict[Alignment, Alignment] = {}

    def leave(place: Place, element: WalkedElement[NqlType]) -> NqlType:
        here = place.type
        cardinality = here.cardinality
        # The first list on its path: a fresh alignment, one per old one.
        if place.lists_above == 0 and cardinality:
            first, *rest = cardinality
            if first.alignment not in fresh:
                fresh[first.alignment] = Alignment(minted)
            cardinality = (Axis(fresh[first.alignment], optional=first.optional), *rest)
        return NqlType(rebuilt_element(element), cardinality, optional=here.optional)

    return walk_types((value_type,), leave)


def fresh_renaming(
    expected: NqlType, actual: NqlType, kept: list[Alignment]
) -> dict[Alignment, Alignment] | None:
    """How `actual` renames the fresh alignments of `expected`, two types
    built the same way, each minting its own fresh alignments: an alignment
    of `expected` in `kept` is the same in `actual`, and each other one
    stands for one alignment of `actual`, not in `kept`, with the same
    origin, one-to-one. The renaming maps `actual`'s fresh alignments to
    `expected`'s; None if there is none. It does not compare the types
    otherwise: rename `actual` with `with_renamed_alignments` and compare
    with `same_type`."""
    expected_alignments = alignments_of(expected)
    actual_alignments = alignments_of(actual)
    if len(expected_alignments) != len(actual_alignments):
        return None
    renaming: dict[Alignment, Alignment] = {}
    for old, new in zip(expected_alignments, actual_alignments, strict=True):
        # A kept alignment stays.
        if any(same_alignment(old, k) for k in kept):
            if not same_alignment(new, old):
                return None
            continue
        # A fresh one stands for a fresh one of the same origin.
        if any(same_alignment(new, k) for k in kept):
            return None
        if new.origin != old.origin:
            return None
        if not same_alignment(renaming.setdefault(new, old), old):
            return None
    # Two fresh alignments of `actual` never stand for one of `expected`.
    if len(set(renaming.values())) != len(renaming):
        return None
    return renaming


def with_renamed_alignments(nql_type: NqlType, renaming: dict[Alignment, Alignment]) -> NqlType:
    """`nql_type` with each alignment `renaming` maps replaced, its struct
    fields' types included."""

    def leave(place: Place, element: WalkedElement[NqlType]) -> NqlType:
        here = place.type
        cardinality = tuple(
            Axis(renaming.get(axis.alignment, axis.alignment), optional=axis.optional)
            for axis in here.cardinality
        )
        return NqlType(rebuilt_element(element), cardinality, optional=here.optional)

    return walk_types((nql_type,), leave)
