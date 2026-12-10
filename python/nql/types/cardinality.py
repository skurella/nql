"""Alignments and cardinalities (docs/implementation/cardinality.md)."""

from __future__ import annotations

from dataclasses import dataclass, field
from enum import Enum


class Minted(Enum):
    """What an operator minted an alignment as."""

    ROWS = "rows"  # a filter's kept rows, a flatten's concatenated list
    GROUPS = "groups"  # a group's groups
    VALUE = "value"  # one list per group: the group's rows
    LITERAL = "literal"  # the lists a list literal builds
    # the lists of an element picked out of a list, which keep their rows but
    # no longer belong to the list's row they came from: `single`'s
    PICKED = "picked"


@dataclass(frozen=True)
class CatalogEntry:
    """The catalog entry an alignment belongs to: a table, or a nested list
    field, as a dotted path (`degrees.years`)."""

    path: str


@dataclass(frozen=True, eq=False)
class Alignment:
    """An alignment (docs/implementation/alignments.md), and how it was made: by the
    catalog, or minted by an operator. Which node minted it is found in the
    plan."""

    origin: CatalogEntry | Minted


@dataclass(frozen=True)
class Axis:
    """One position in a cardinality: the alignment of the lists at that
    level, and whether such a list may be null (`optional`). `descending`
    says that `desc` marked the lists at that level to be sorted in
    descending order: only `sort` reads it, and it takes no part in
    comparing axes."""

    alignment: Alignment
    optional: bool = field(kw_only=True)
    descending: bool = field(default=False, kw_only=True, compare=False)


type Cardinality = tuple[Axis, ...]


def without_directions(cardinality: Cardinality, depth: int) -> Cardinality:
    """`cardinality` with its first `depth` axes ascending: the lists of a
    value computed from a marked list, which are new lists."""
    return (
        *(Axis(axis.alignment, optional=axis.optional) for axis in cardinality[:depth]),
        *cardinality[depth:],
    )


def same_alignment(a: Alignment, b: Alignment) -> bool:
    return a is b


def same_axis(a: Axis, b: Axis, *, alignments: bool = True, optional: bool = True) -> bool:
    """Whether `a` and `b` are the same axis. Without `alignments`, their
    alignments may differ; without `optional`, so may whether a list there
    may be null."""
    alignment_differs = alignments and not same_alignment(a.alignment, b.alignment)
    optional_differs = optional and a.optional != b.optional
    return not (alignment_differs or optional_differs)


def same_cardinality(
    a: Cardinality, b: Cardinality, *, alignments: bool = True, optional: bool = True
) -> bool:
    """Whether `a` and `b` have as many axes, each the same as `same_axis`
    compares them."""
    if len(a) != len(b):
        return False
    return all(
        same_axis(x, y, alignments=alignments, optional=optional) for x, y in zip(a, b, strict=True)
    )


def has_alignment(cardinality: Cardinality, alignment: Alignment) -> bool:
    """Whether an axis of `cardinality` has `alignment`."""
    return any(same_alignment(axis.alignment, alignment) for axis in cardinality)
