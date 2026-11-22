"""Alignments and cardinalities (docs/cardinality.md)."""

from __future__ import annotations

from dataclasses import dataclass, field
from enum import Enum
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from nql.planner.lqp import AbstractLQPNode


class Minted(Enum):
    """What an LQP node minted an alignment as."""

    ROWS = "rows"  # a filter's kept rows, a flatten's concatenated list
    GROUPS = "groups"  # a group's groups
    VALUE = "value"  # one list per group: the group's rows


@dataclass(eq=False)
class Alignment:
    """An alignment (docs/cardinality.md). A catalog alignment has no
    minter; a minted one is claimed by its minting node on construction,
    after the alignment itself is created, so both fields start empty. The
    minter is recorded, not kept up to date: a later rewrite may replace the
    node."""

    minter: AbstractLQPNode | None = field(default=None, init=False, repr=False)
    minted_as: Minted | None = field(default=None, init=False)


@dataclass(frozen=True)
class Axis:
    """One position in a cardinality: the alignment of the lists at that
    level, and whether such a list may be null (`optional`)."""

    alignment: Alignment
    optional: bool = field(kw_only=True)


type Cardinality = tuple[Axis, ...]


def claim(minter: AbstractLQPNode, minted: tuple[tuple[Alignment, Minted], ...]) -> None:
    """`minter` mints each alignment in `minted` as the given kind. Each must
    be distinct and not yet claimed; they are checked before any is
    claimed."""
    alignments = [alignment for alignment, _ in minted]
    assert len({id(alignment) for alignment in alignments}) == len(alignments), (
        f"{type(minter).__name__} mints one alignment twice"
    )
    for alignment in alignments:
        assert alignment.minter is None, (
            f"{type(minter).__name__} mints an alignment {type(alignment.minter).__name__} "
            "already minted"
        )
    for alignment, minted_as in minted:
        alignment.minter = minter
        alignment.minted_as = minted_as


def same_alignment(a: Alignment, b: Alignment) -> bool:
    return a is b


def same_axis(a: Axis, b: Axis) -> bool:
    return same_alignment(a.alignment, b.alignment) and a.optional == b.optional


def same_cardinality(a: Cardinality, b: Cardinality) -> bool:
    return len(a) == len(b) and all(same_axis(x, y) for x, y in zip(a, b, strict=True))


def has_alignment(cardinality: Cardinality, alignment: Alignment) -> bool:
    """Whether an axis of `cardinality` has `alignment`."""
    return any(same_alignment(axis.alignment, alignment) for axis in cardinality)
