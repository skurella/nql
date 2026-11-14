from __future__ import annotations

from dataclasses import dataclass

from nql.exec.ops import AggregateOp, BinaryOp, UnaryOp
from nql.types import NqlType


@dataclass(eq=False)
class AbstractLQPNode:
    output_type: NqlType


@dataclass(eq=False)
class LiteralNode(AbstractLQPNode):
    value: int | float | str | bool


@dataclass(eq=False)
class ProjectionNode(AbstractLQPNode):
    """Assembles a struct from a set of named bindings. Covers both struct
    literals and projections over a named input — both lower to this node.
    For singleton output (output_type.cardinality is empty), `input` is
    None and the bindings reach their data through FieldAccessNodes (or
    direct edges for sibling refs). For table output, `input` carries
    the producing LQP node and serves as a uniform shape source — used
    by the executor when bindings don't naturally cover the input
    (`customers.{}`) and as the donor for any future lifts."""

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
    """Materializes a producer at the cardinality of `donor`, followed by the
    producer's levels past `zip_depth`.

    The first `zip_depth` levels of producer and donor are paired (zipped);
    the producer is repeated (broadcast) over the donor's remaining levels.
    The executor reads only the donor value's lengths; the donor's data is
    otherwise irrelevant to the lifted result.
    """

    producer: LQPNode
    donor: LQPNode
    zip_depth: int

    def __post_init__(self) -> None:
        producer_cardinality = self.producer.output_type.cardinality
        donor_cardinality = self.donor.output_type.cardinality
        assert 0 <= self.zip_depth < len(donor_cardinality), (
            f"zip_depth {self.zip_depth} leaves no donor level to add to {donor_cardinality}"
        )
        assert producer_cardinality[: self.zip_depth] == donor_cardinality[: self.zip_depth], (
            f"producer {producer_cardinality} and donor {donor_cardinality} "
            f"differ in their first {self.zip_depth} levels"
        )
        assert (
            self.output_type.cardinality
            == donor_cardinality + producer_cardinality[self.zip_depth :]
        ), (
            f"LiftNode output {self.output_type.cardinality} inconsistent with producer "
            f"{producer_cardinality}, donor {donor_cardinality} and zip_depth {self.zip_depth}"
        )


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
    """Partitions `input` rows by `key`, a projection over `input` giving one
    key struct per row. The output contains the key fields
    plus `value`, a nested table of each group's rows. The node's
    `output_type` is load-bearing: `value` rows keep exactly the input fields
    listed by `value`'s type, which the annotator decides."""

    input: LQPNode
    key: LQPNode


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
    """Reduces `operand` along every cardinality axis it does not share with
    the aggregate's enclosing context `K`. `output_type.cardinality` is the
    shared prefix of `K` and `operand.output_type.cardinality`, a strict
    prefix of the latter; all axes past it fold into one reduction (no
    separate axis-merge node). This is the only LQP operator
    that lowers cardinality depth — `LiftNode` raises it, `FilterNode` and
    `ProjectionNode` preserve it."""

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
