from __future__ import annotations

from dataclasses import dataclass

from nql.exec.ops import BinaryOp, UnaryOp
from nql.types import NqlType


@dataclass(eq=False)
class AbstractLQPNode:
    output_type: NqlType


@dataclass(eq=False)
class LiteralNode(AbstractLQPNode):
    value: int | float | str | bool


@dataclass(eq=False)
class StructNode(AbstractLQPNode):
    fields: tuple[tuple[str, LQPNode], ...]


@dataclass(eq=False)
class ProjectionNode(AbstractLQPNode):
    """A projection's output. Same field shape as StructNode but a distinct
    node kind: once streams land, projection over a stream is per-row while
    a struct literal is one-shot. The input is reachable through the
    FieldAccessNodes that bindings reference; no separate input edge."""

    fields: tuple[tuple[str, LQPNode], ...]


@dataclass(eq=False)
class FieldAccessNode(AbstractLQPNode):
    """Reads one field of a complex-typed producer. Appears wherever a
    consumer crosses an operator boundary to destructure a complex value
    (per docs/lqp.md). Sibling refs inside a struct/projection body
    resolve to the bound node directly and do not produce one of these."""

    producer: LQPNode
    field_name: str


@dataclass(eq=False)
class ScanNode(AbstractLQPNode):
    """Leaf node representing a named catalog lookup. The value is resolved at
    execution time, keeping the LQP data-independent. For singleton entries
    (scalars, structs) output_type has empty cardinality; for table entries
    (future) the annotator will mint a fresh alignment into output_type."""

    key: str


@dataclass(eq=False)
class BinaryExprNode(AbstractLQPNode):
    op: BinaryOp
    left: LQPNode
    right: LQPNode


@dataclass(eq=False)
class UnaryExprNode(AbstractLQPNode):
    op: UnaryOp
    operand: LQPNode


type LQPNode = (
    LiteralNode
    | StructNode
    | ProjectionNode
    | FieldAccessNode
    | BinaryExprNode
    | UnaryExprNode
    | ScanNode
)
