from __future__ import annotations

from abc import ABC, abstractmethod
from dataclasses import dataclass
from typing import assert_never

from nql.functions.kernels import Aggregate, BinaryOp, UnaryOp
from nql.types import NqlType, StructType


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
    (`customers.{}`) and as the donor for the lifts of names and literals
    in its fields."""

    fields: tuple[tuple[str, LQPNode], ...]
    input: LQPNode | None

    def __post_init__(self) -> None:
        output_cardinality = self.output_type.cardinality
        if output_cardinality:
            assert self.input is not None, (
                f"a projection with table output {output_cardinality} needs an input"
            )
        else:
            assert self.input is None, (
                "a projection with single-struct output takes no input, got one at "
                f"{self.input.output_type.cardinality}"
            )
        if self.input is not None:
            input_cardinality = self.input.output_type.cardinality
            assert input_cardinality == output_cardinality, (
                f"ProjectionNode input {input_cardinality} differs from output {output_cardinality}"
            )
        for name, field in self.fields:
            field_cardinality = field.output_type.cardinality
            assert field_cardinality[: len(output_cardinality)] == output_cardinality, (
                f"ProjectionNode field {name!r} at {field_cardinality} "
                f"does not start with output {output_cardinality}"
            )


@dataclass(eq=False)
class FieldAccessNode(AbstractLQPNode):
    """Reads one field of a complex-typed producer. Appears wherever a
    consumer crosses an operator boundary to destructure a complex value
    (per docs/lqp.md). Sibling refs inside a struct/projection body
    resolve to the bound node directly and do not produce one of these."""

    producer: LQPNode
    field_name: str

    def __post_init__(self) -> None:
        producer_cardinality = self.producer.output_type.cardinality
        output_cardinality = self.output_type.cardinality
        assert output_cardinality[: len(producer_cardinality)] == producer_cardinality, (
            f"FieldAccessNode output {output_cardinality} "
            f"does not start with producer {producer_cardinality}"
        )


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
    cardinality prefix and mints a fresh alignment for the last axis
    because the row set changes."""

    input: LQPNode
    predicate: LQPNode

    def __post_init__(self) -> None:
        _check_mints_last_level(self, "predicate", self.predicate)


@dataclass(eq=False)
class GroupByNode(AbstractLQPNode):
    """Partitions `input` rows by `key`, a projection over `input` giving one
    key struct per row. Each output row is `{key, value}`: the group's key
    struct, and `value`, a nested table of the group's rows. The node's
    `output_type` is load-bearing: `value` rows keep exactly the input fields
    listed by `value`'s type, which `group`'s declaration decides.

    The groups are formed once per row of the enclosing context `K`, the
    output's cardinality without its last axis: every axis of `input` past
    `K` is concatenated into one list of rows first. The output mints a fresh
    alignment for its groups."""

    input: LQPNode
    key: LQPNode

    def __post_init__(self) -> None:
        input_cardinality = self.input.output_type.cardinality
        key_cardinality = self.key.output_type.cardinality
        output_cardinality = self.output_type.cardinality
        assert key_cardinality == input_cardinality, (
            f"GroupByNode key at {key_cardinality} differs from input {input_cardinality}"
        )
        assert output_cardinality, "GroupByNode output has empty cardinality"
        context = output_cardinality[:-1]
        assert (
            len(input_cardinality) > len(context) and input_cardinality[: len(context)] == context
        ), f"GroupByNode input {input_cardinality} does not extend its context {context}"
        assert output_cardinality[-1] not in input_cardinality, (
            f"GroupByNode output {output_cardinality} does not mint a fresh alignment "
            f"for its groups (input {input_cardinality})"
        )
        # Each output row is `{key, value}`: the group's key struct, and its
        # rows with input fields only, in input order.
        input_struct = self.input.output_type.element
        output_struct = self.output_type.element
        assert isinstance(input_struct, StructType), "GroupByNode input is not a struct"
        assert isinstance(output_struct, StructType), "GroupByNode output is not a struct"
        output_names = [field_def.name for field_def in output_struct.fields]
        assert output_names == ["key", "value"], (
            f"GroupByNode output fields {output_names} are not ['key', 'value']"
        )
        assert output_struct.get_field("key").field_type == NqlType(self.key.output_type.element), (
            "GroupByNode output key is not its key's element"
        )
        value_type = output_struct.get_field("value").field_type
        value_struct = value_type.element
        assert isinstance(value_struct, StructType) and len(value_type.cardinality) == 1, (
            "GroupByNode output value is not a list of structs"
        )
        assert value_struct.fields == tuple(
            field_def for field_def in input_struct.fields if field_def in value_struct.fields
        ), "GroupByNode output value has fields its input does not, or in another order"


@dataclass(eq=False)
class FlattenNode(AbstractLQPNode):
    """Concatenates every axis of `input` past the enclosing context `K` into
    one list, once per row of `K`. `K` is the output's cardinality without
    its last axis; the input has at least two axes past it, and the output
    mints a fresh alignment for the concatenated list."""

    input: LQPNode

    def __post_init__(self) -> None:
        # The element type is kept.
        assert self.output_type.element == self.input.output_type.element, (
            f"FlattenNode output element {self.output_type.element} "
            f"differs from input element {self.input.output_type.element}"
        )
        # The input extends K by at least two axes.
        assert self.output_type.cardinality, "FlattenNode output has empty cardinality"
        context = self.output_type.cardinality[:-1]
        assert (
            len(self.input.output_type.cardinality) >= len(context) + 2
            and self.input.output_type.cardinality[: len(context)] == context
        ), (
            f"FlattenNode input {self.input.output_type.cardinality} does not have two axes "
            f"past its context {context}"
        )
        # The concatenated list has a fresh alignment.
        assert self.output_type.cardinality[-1] not in self.input.output_type.cardinality, (
            f"FlattenNode output {self.output_type.cardinality} does not mint a fresh "
            f"alignment (input {self.input.output_type.cardinality})"
        )


@dataclass(eq=False)
class ScanNode(AbstractLQPNode):
    """Leaf node representing a named catalog lookup. The value is resolved at
    execution time, keeping the LQP data-independent. For singleton entries
    (scalars, structs) output_type has empty cardinality; for table entries
    output_type carries the alignments the entry was registered with."""

    key: str


@dataclass(eq=False)
class BinaryExprNode(AbstractLQPNode):
    op: BinaryOp
    left: LQPNode
    right: LQPNode

    def __post_init__(self) -> None:
        left_cardinality = self.left.output_type.cardinality
        right_cardinality = self.right.output_type.cardinality
        output_cardinality = self.output_type.cardinality
        assert left_cardinality == right_cardinality == output_cardinality, (
            f"BinaryExprNode left {left_cardinality}, right {right_cardinality} "
            f"and output {output_cardinality} differ"
        )


@dataclass(eq=False)
class UnaryExprNode(AbstractLQPNode):
    op: UnaryOp
    operand: LQPNode

    def __post_init__(self) -> None:
        operand_cardinality = self.operand.output_type.cardinality
        output_cardinality = self.output_type.cardinality
        assert operand_cardinality == output_cardinality, (
            f"UnaryExprNode operand {operand_cardinality} differs from output {output_cardinality}"
        )


@dataclass(eq=False)
class AggregateNode(AbstractLQPNode):
    """Reduces `operand` along every axis past the aggregate's enclosing
    context `K`. `output_type.cardinality` is `K`, and the operand's
    cardinality starts with `K` and is longer; all axes past it fold into
    one reduction (no separate merge node)."""

    function: Aggregate
    operand: LQPNode

    def __post_init__(self) -> None:
        operand_cardinality = self.operand.output_type.cardinality
        output_cardinality = self.output_type.cardinality
        assert (
            len(output_cardinality) < len(operand_cardinality)
            and operand_cardinality[: len(output_cardinality)] == output_cardinality
        ), (
            f"AggregateNode output {output_cardinality} "
            f"is not a strict prefix of operand {operand_cardinality}"
        )


def _check_mints_last_level(node: FilterNode, per_row_name: str, per_row: LQPNode) -> None:
    """`per_row` (the filter's predicate) is at the input's cardinality; the
    output keeps the input's outer levels and mints a fresh alignment for the
    last one."""
    kind = type(node).__name__
    input_cardinality = node.input.output_type.cardinality
    per_row_cardinality = per_row.output_type.cardinality
    output_cardinality = node.output_type.cardinality
    assert input_cardinality, f"{kind} input has empty cardinality"
    assert per_row_cardinality == input_cardinality, (
        f"{kind} {per_row_name} at {per_row_cardinality} differs from input {input_cardinality}"
    )
    assert (
        len(output_cardinality) == len(input_cardinality)
        and output_cardinality[:-1] == input_cardinality[:-1]
    ), (
        f"{kind} output {output_cardinality} does not keep the outer levels "
        f"of input {input_cardinality}"
    )
    assert output_cardinality[-1] is not input_cardinality[-1], (
        f"{kind} output {output_cardinality} does not mint a fresh alignment "
        f"for the last level of input {input_cardinality}"
    )


type LQPNode = (
    LiteralNode
    | ProjectionNode
    | FieldAccessNode
    | LiftNode
    | FilterNode
    | GroupByNode
    | FlattenNode
    | BinaryExprNode
    | UnaryExprNode
    | AggregateNode
    | ScanNode
)


class LQPVisitor[R](ABC):
    """Visits an LQP bottom-up, each node once. `visit` visits a node's
    slots in the order the text plan numbers them, then calls `visit_node`.
    A node read by several slots is visited once; `visit` returns the cached
    result, so `visit_node` gets the result of the node a slot points to by
    calling `visit` on it."""

    def __init__(self) -> None:
        self._results: dict[LQPNode, R] = {}

    def visit(self, node: LQPNode) -> R:
        if node in self._results:
            return self._results[node]
        for slot_node in _slot_nodes(node):
            self.visit(slot_node)
        result = self.visit_node(node)
        self._results[node] = result
        return result

    @abstractmethod
    def visit_node(self, node: LQPNode) -> R:
        """The result for `node`. The nodes in its slots have been visited;
        read their results with `self.visit`."""


def _slot_nodes(node: LQPNode) -> tuple[LQPNode, ...]:
    """The nodes `node`'s slots point to, in the order the text plan numbers
    them."""
    match node:
        case LiteralNode() | ScanNode():
            return ()
        case ProjectionNode(fields=fields, input=input_node):
            input_nodes = (input_node,) if input_node is not None else ()
            return input_nodes + tuple(child for _, child in fields)
        case FieldAccessNode(producer=producer):
            return (producer,)
        case LiftNode(producer=producer, donor=donor):
            return (producer, donor)
        case FilterNode(input=input_node, predicate=predicate):
            return (input_node, predicate)
        case GroupByNode(input=input_node, key=key_node):
            return (input_node, key_node)
        case FlattenNode(input=input_node):
            return (input_node,)
        case BinaryExprNode(left=left, right=right):
            return (left, right)
        case UnaryExprNode(operand=operand) | AggregateNode(operand=operand):
            return (operand,)
        case _:
            assert_never(node)
