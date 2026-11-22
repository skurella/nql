"""Alignments and cardinalities (docs/cardinality.md)."""

from __future__ import annotations

from dataclasses import dataclass, field


@dataclass(eq=False)
class Alignment:
    pass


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
