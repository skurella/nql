"""The alignments in a type: finding them, minting fresh ones and
matching fresh ones (docs/alignment-identity.md)."""

from __future__ import annotations

from nql.types.cardinality import Alignment, Axis, Minted, fresh_alignment, same_alignment
from nql.types.element import ElementType, FieldDef, StructType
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


def with_fresh_nested_lists(
    element: ElementType, minted: Minted, fresh: dict[Alignment, Alignment]
) -> ElementType:
    """`element` with a fresh alignment, minted as `minted`, for the first
    axis of each of its nested list fields, through struct fields that are
    not lists. An operator that moves an element away from the axis that
    owns its nested lists mints these (docs/alignment-identity.md). `fresh`
    maps each old alignment to its fresh one, shared with the caller and
    filled as it goes, so lists that shared an alignment share the fresh
    one."""
    match element:
        case StructType(fields=fields):
            return StructType(
                fields=tuple(
                    FieldDef(f.name, with_fresh_first_list(f.field_type, minted, fresh))
                    for f in fields
                )
            )
        case _:
            return element


def with_fresh_first_list(
    value_type: NqlType, minted: Minted, fresh: dict[Alignment, Alignment]
) -> NqlType:
    """`value_type` with a fresh alignment, through `fresh`, for the first
    list on each path into it: its own first axis when it is a list,
    otherwise the first axis of each nested list field
    (`with_fresh_nested_lists`). Deeper lists keep theirs."""
    if not value_type.cardinality:
        return NqlType(
            with_fresh_nested_lists(value_type.element, minted, fresh),
            (),
            optional=value_type.optional,
        )
    first, *rest = value_type.cardinality
    renamed = Axis(fresh_alignment(first.alignment, minted, fresh), optional=first.optional)
    return NqlType(value_type.element, (renamed, *rest), optional=value_type.optional)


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
    cardinality = tuple(
        Axis(renaming.get(axis.alignment, axis.alignment), optional=axis.optional)
        for axis in nql_type.cardinality
    )
    match nql_type.element:
        case StructType(fields=fields):
            element: ElementType = StructType(
                fields=tuple(
                    FieldDef(f.name, with_renamed_alignments(f.field_type, renaming))
                    for f in fields
                )
            )
        case _:
            element = nql_type.element
    return NqlType(element, cardinality, optional=nql_type.optional)
