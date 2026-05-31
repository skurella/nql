from __future__ import annotations

from dataclasses import dataclass

from nql.exec.ops import AggregateOp, BinaryOp, UnaryOp
from nql.type_syntax import TypeValue
from nql.types import NqlType


@dataclass(eq=False)
class AbstractLQPNode:
    output_type: NqlType


@dataclass(eq=False)
class LiteralNode(AbstractLQPNode):
    """A constant leaf. The value is a scalar (`42`, `"x"`) or a type used as a
    value (`int`, `struct(a: int)`), which stays structured as a `TypeValue`
    and is rendered to its canonical NQL string only at the JSON boundary.
    `output_type` distinguishes the two cases (`int` vs `type`). Syntactically
    distinct type expressions collapse to this single constant after
    const-evaluation; only their `output_type` and payload differ."""

    value: int | float | str | bool | TypeValue


@dataclass(eq=False)
class ProjectionNode(AbstractLQPNode):
    """Assembles a struct from a set of named bindings. Covers both struct
    literals and projections over a named input — both lower to this node.
    For singleton output (output_type.cardinality is empty), `input` is
    None and the bindings reach their data through FieldAccessNodes (or
    direct edges for sibling refs). For table output, `input` carries
    the producing LQP node and serves as a uniform shape source — used
    by the executor when bindings don't naturally cover the input
    (`customers{}`) and as the donor for any future lifts."""

    fields: tuple[tuple[str, LQPNode], ...]
    input: LQPNode | None


@dataclass(eq=False)
class FieldAccessNode(AbstractLQPNode):
    """Reads one field of a complex-typed producer. Appears wherever a
    consumer crosses an operator boundary to destructure a complex value
    (per docs/lqp.md). Sibling refs inside a struct/projection body
    resolve to the bound node directly and do not produce one of these."""

    producer: LQPNode
    field_name: str


@dataclass(eq=False)
class LiftNode(AbstractLQPNode):
    """Materializes a producer at the cardinality of `donor`.

    The executor reads only the donor value's length; the donor's data is
    otherwise irrelevant to the lifted result.
    """

    producer: LQPNode
    donor: LQPNode


@dataclass(eq=False)
class FilterNode(AbstractLQPNode):
    """Selects elements from `input` using a bool predicate at the same
    cardinality. The output type preserves the input type's outer
    cardinality prefix and mints a fresh alignment in place of the last
    axis, so a filtered result cannot be used pointwise with the
    unfiltered input."""

    input: LQPNode
    predicate: LQPNode


@dataclass(eq=False)
class GroupByNode(AbstractLQPNode):
    """Partitions `input` rows by scalar key fields. The output contains the
    key fields plus `value`, a nested table of non-key input fields per group."""

    input: LQPNode
    keys: tuple[str, ...]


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


@dataclass(eq=False)
class AggregateNode(AbstractLQPNode):
    """Reduces `operand` along its innermost cardinality axis. The output
    type's cardinality is `operand.output_type.cardinality[:-1]`. This is
    the only LQP operator that lowers cardinality depth — `LiftNode`
    raises it, `FilterNode` and `ProjectionNode` preserve it."""

    op: AggregateOp
    operand: LQPNode


type LQPNode = (
    LiteralNode
    | ProjectionNode
    | FieldAccessNode
    | LiftNode
    | FilterNode
    | GroupByNode
    | BinaryExprNode
    | UnaryExprNode
    | AggregateNode
    | ScanNode
)
