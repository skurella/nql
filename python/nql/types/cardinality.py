"""Alignments and cardinalities (docs/cardinality.md)."""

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
    """An alignment (docs/cardinality.md), and how it was made: by the
    catalog, or minted by an operator. Which node minted it is found in the
    plan."""

    origin: CatalogEntry | Minted


@dataclass(frozen=True)
class Axis:
    """One position in a cardinality: the alignment of the lists at that
    level, and whether such a list may be null (`optional`)."""

    alignment: Alignment
    optional: bool = field(kw_only=True)


type Cardinality = tuple[Axis, ...]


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


def fresh_alignment(old: Alignment, minted: Minted, fresh: dict[Alignment, Alignment]) -> Alignment:
    """The fresh alignment, minted as `minted`, that replaces `old`: the one
    `fresh` already has for it, or a new one it records."""
    if old not in fresh:
        fresh[old] = Alignment(minted)
    return fresh[old]
