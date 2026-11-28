"""Alignments and cardinalities (docs/cardinality.md)."""

from __future__ import annotations

from dataclasses import dataclass, field
from enum import Enum


class Minted(Enum):
    """What an operator minted an alignment as."""

    ROWS = "rows"  # a filter's kept rows, a flatten's concatenated list
    GROUPS = "groups"  # a group's groups
    VALUE = "value"  # one list per group: the group's rows
    ELEMENTS = "elements"  # the elements of a dynamic value a step walks
    CAST = "cast"  # a list level a cast to a list type creates
    ENTRIES = "entries"  # the entries of a dynamic object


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


def same_axis(a: Axis, b: Axis) -> bool:
    return same_alignment(a.alignment, b.alignment) and a.optional == b.optional


def same_cardinality(a: Cardinality, b: Cardinality) -> bool:
    return len(a) == len(b) and all(same_axis(x, y) for x, y in zip(a, b, strict=True))


def has_alignment(cardinality: Cardinality, alignment: Alignment) -> bool:
    """Whether an axis of `cardinality` has `alignment`."""
    return any(same_alignment(axis.alignment, alignment) for axis in cardinality)
