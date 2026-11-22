"""Alignments and cardinalities (docs/cardinality.md)."""

from __future__ import annotations

from collections.abc import Iterable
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
    # Set only by `union`; read through `representative`.
    parent: Alignment | None = field(default=None, init=False, repr=False)

    def representative(self) -> Alignment:
        """The alignment that stands for every alignment unioned with this one."""
        root = self
        while root.parent is not None:
            root = root.parent
        # Point every alignment on the way straight at the representative.
        alignment = self
        while alignment.parent is not None:
            alignment.parent, alignment = root, alignment.parent
        return root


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
        assert alignment.parent is None, f"{type(minter).__name__} mints a unioned alignment"
    for alignment, minted_as in minted:
        alignment.minter = minter
        alignment.minted_as = minted_as


def union(kept: Alignment, absorbed: Alignment) -> None:
    """Makes `kept` and `absorbed` the same alignment; `kept`'s representative
    stays the representative, unless only `absorbed`'s comes from the catalog.
    A catalog alignment outlives a query (a catalog serves many queries), so
    it never gets a parent: two catalog alignments are never unioned, and
    neither is an alignment not yet claimed."""
    union_all(((kept, absorbed),))


def union_all(pairs: Iterable[tuple[Alignment, Alignment]]) -> None:
    """Unions each pair of alignments, as `union` does. The unions are first
    made on a scratch table, so a pair that would union two catalog (or
    unclaimed) alignments fails before any is unioned."""
    # Scratch union-find over the current representatives.
    scratch: dict[int, Alignment] = {}

    def root(alignment: Alignment) -> Alignment:
        alignment = alignment.representative()
        while id(alignment) in scratch:
            alignment = scratch[id(alignment)]
        return alignment

    links: list[tuple[Alignment, Alignment]] = []
    for kept, absorbed in pairs:
        kept_root, absorbed_root = root(kept), root(absorbed)
        if kept_root is absorbed_root:
            continue
        if absorbed_root.minter is None:
            kept_root, absorbed_root = absorbed_root, kept_root
        assert absorbed_root.minter is not None, "union of two catalog (or unclaimed) alignments"
        scratch[id(absorbed_root)] = kept_root
        links.append((kept_root, absorbed_root))
    # Every check passed: make the unions.
    for kept_root, absorbed_root in links:
        absorbed_root.parent = kept_root


def same_alignment(a: Alignment, b: Alignment) -> bool:
    return a.representative() is b.representative()


def same_axis(a: Axis, b: Axis) -> bool:
    return same_alignment(a.alignment, b.alignment) and a.optional == b.optional


def same_cardinality(a: Cardinality, b: Cardinality) -> bool:
    return len(a) == len(b) and all(same_axis(x, y) for x, y in zip(a, b, strict=True))


def has_alignment(cardinality: Cardinality, alignment: Alignment) -> bool:
    """Whether an axis of `cardinality` has `alignment`."""
    return any(same_alignment(axis.alignment, alignment) for axis in cardinality)
