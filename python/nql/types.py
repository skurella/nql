from __future__ import annotations

from dataclasses import dataclass, replace
from itertools import takewhile

# --- Cardinality ------------------------------------------------------------


@dataclass(eq=False)
class Alignment:
    pass


type Cardinality = tuple[Alignment, ...]


def _longest_common_prefix(left: Cardinality, right: Cardinality) -> Cardinality:
    """Return the longest common prefix of two cardinality stacks."""
    return tuple(
        left_alignment
        for left_alignment, _ in takewhile(
            lambda pair: pair[0] is pair[1],
            zip(left, right, strict=False),
        )
    )


def lift_cardinality(t: NqlType, parent: Cardinality) -> NqlType:
    """Fit `t` into `parent` using longest-common-prefix absorption.

    If `parent = P ++ K` and `t.cardinality = P ++ C`, the lifted
    effective cardinality is `P ++ K ++ C = parent ++ C`. This covers
    ordinary prefix lifts, natural nesting, and divergent nested
    embedding.
    """
    shared = _longest_common_prefix(parent, t.cardinality)
    parent_suffix = parent[len(shared) :]
    t_cardinality_suffix = t.cardinality[len(shared) :]
    # After the shared prefix, the parent and value suffixes must be
    # disjoint. For example, fitting value `(a, c, d)` into parent
    # `(a, b, c)` would otherwise produce `(a, b, c, c, d)`, duplicating
    # the `c` alignment after the stacks have already diverged.
    assert set(parent_suffix).isdisjoint(t_cardinality_suffix), (
        "alignment combination is not supported"
    )
    cardinality = parent + t_cardinality_suffix
    if cardinality == t.cardinality:
        return t
    return replace(t, cardinality=cardinality)


def fresh_axes(t: NqlType) -> NqlType:
    """`t` with every axis, its own and its fields', replaced by a fresh one
    (one per original axis). Each reference to a catalog table is a value of
    its own, unrelated to the rows of another reference to it."""
    fresh: dict[Alignment, Alignment] = {}

    def rename(cardinality: Cardinality) -> Cardinality:
        for alignment in cardinality:
            if alignment not in fresh:
                fresh[alignment] = Alignment()
        return tuple(fresh[a] for a in cardinality)

    def copy(nested: NqlType) -> NqlType:
        if isinstance(nested, StructType):
            nested = replace(
                nested,
                fields=tuple(replace(f, field_type=copy(f.field_type)) for f in nested.fields),
            )
        return replace(nested, cardinality=rename(nested.cardinality))

    return copy(t)


def lower_cardinality(t: NqlType, prefix: Cardinality) -> NqlType:
    """Strip `prefix` from the start of `t.cardinality`. Used to convert
    a binding's effective type to its relative type before storing in a
    FieldDef under a struct of that prefix cardinality."""
    if not prefix:
        return t
    assert t.cardinality[: len(prefix)] == prefix
    return replace(t, cardinality=t.cardinality[len(prefix) :])


def aggregate_cardinality(
    operand_cardinality: Cardinality, context: Cardinality
) -> Cardinality | None:
    """The result cardinality of an aggregate whose operand is at
    `operand_cardinality`, evaluated in `context`: the axes the operand
    shares with the context. Every remaining operand axis is folded. None
    when there is no remaining axis, i.e. nothing to fold."""
    shared = _longest_common_prefix(operand_cardinality, context)
    if len(operand_cardinality) == len(shared):
        return None
    return shared


def common_cardinality(left: Cardinality, right: Cardinality) -> Cardinality | None:
    """Return the longer cardinality when one stack is a prefix of the other.

    This is intentionally less general than `lift_cardinality`: binary
    operators need exact pointwise operands after lifting, so divergent
    stacks such as `(A, B)` and `(A, C)` are rejected rather than fitted
    into `(A, B, C)`.
    """
    shared = _longest_common_prefix(left, right)
    if shared == left:
        return right
    if shared == right:
        return left
    return None


# --- Scalar types -----------------------------------------------------------


@dataclass(frozen=True)
class AbstractScalarType:
    cardinality: Cardinality = ()


@dataclass(frozen=True)
class IntType(AbstractScalarType):
    pass


@dataclass(frozen=True)
class TextType(AbstractScalarType):
    pass


@dataclass(frozen=True)
class FloatType(AbstractScalarType):
    pass


@dataclass(frozen=True)
class BoolType(AbstractScalarType):
    pass


@dataclass(frozen=True)
class TimestampType(AbstractScalarType):
    pass


type ScalarType = IntType | TextType | FloatType | BoolType | TimestampType


# --- Composite types --------------------------------------------------------


@dataclass(frozen=True)
class FieldDef:
    name: str
    field_type: NqlType


@dataclass(frozen=True)
class StructType:
    fields: tuple[FieldDef, ...]
    cardinality: Cardinality = ()

    def has_field(self, name: str) -> bool:
        return any(f.name == name for f in self.fields)

    def get_field(self, name: str) -> FieldDef:
        for f in self.fields:
            if f.name == name:
                return f
        raise KeyError(name)


type NqlType = ScalarType | StructType
