"""Alignments and cardinalities (docs/cardinality.md)."""

from __future__ import annotations

from dataclasses import dataclass


@dataclass(eq=False)
class Alignment:
    pass


type Cardinality = tuple[Alignment, ...]


def same_alignment(a: Alignment, b: Alignment) -> bool:
    return a is b


def same_cardinality(a: Cardinality, b: Cardinality) -> bool:
    return len(a) == len(b) and all(same_alignment(x, y) for x, y in zip(a, b, strict=True))
