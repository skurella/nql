from __future__ import annotations

from dataclasses import dataclass
from enum import Enum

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
    """Assembles a struct from a set of named fields. Covers both struct
    literals and projections over a named input — both lower to this node.
    For singleton output (output_type.cardinality is empty), `input` is
    None and the fields reach their data through FieldAccessNodes (or
    direct edges for sibling refs). For table output, `input` carries
    the producing LQP node and serves as a uniform shape source — used
    by the executor when fields don't naturally cover the input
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
    (per docs/lqp.md). Sibling refs inside a struct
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
    output's cardinality without its last axis, from the rows on `input`'s
    one axis past `K`. The output mints a fresh alignment for its groups."""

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
        assert len(input_cardinality) == len(context) + 1, (
            f"GroupByNode input {input_cardinality} is not one axis past its context {context}"
        )
        assert input_cardinality[:-1] == context, (
            f"GroupByNode input {input_cardinality} is not one axis past its context {context}"
        )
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
    """Reduces `operand` along its first axis past the aggregate's
    enclosing context `K`. `output_type.cardinality` is `K`, and the
    operand's cardinality starts with `K` and is longer; any axes past the
    folded one belong to its elements, which only a `function` that accepts
    lists takes."""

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
        if not self.function.accepts_lists:
            assert len(operand_cardinality) - len(output_cardinality) == 1, (
                f"AggregateNode {self.function.name} does not accept list elements"
            )


@dataclass(eq=False)
class SkipNullNode(AbstractLQPNode):
    """The input of a step on an optional value (docs/types.md): `input`, with
    the value `depth` levels in, one per row of the step's enclosing context
    `K`, present. Where that value is null, the step skips the row: the value
    there is SKIPPED, which every node passes through without computing, so
    the step's body is not evaluated for it. The step's RestoreNullNode turns
    the result back into null there."""

    input: LQPNode
    depth: int

    def __post_init__(self) -> None:
        input_type = self.input.output_type
        assert input_type.is_optional_at(self.depth), (
            f"SkipNullNode input is not optional at depth {self.depth}"
        )
        assert self.output_type == input_type.with_optional_at(self.depth, False), (
            "SkipNullNode output is not its input made present"
        )


@dataclass(eq=False)
class RestoreNullNode(AbstractLQPNode):
    """The result of a step on an optional value: `value`, the step's result
    computed over a SkipNullNode of `mask`, null in each row of the step's
    enclosing context `K`, the first `depth` axes, where `mask`, the step's
    input, is null."""

    value: LQPNode
    mask: LQPNode
    depth: int

    def __post_init__(self) -> None:
        value_type = self.value.output_type
        mask_type = self.mask.output_type
        assert mask_type.is_optional_at(self.depth), (
            f"RestoreNullNode mask is not optional at depth {self.depth}"
        )
        assert (
            value_type.cardinality[: self.depth] == mask_type.cardinality[: self.depth]
            and len(value_type.cardinality) >= self.depth
        ), "RestoreNullNode value and mask do not share the step's context"
        assert self.output_type == value_type.with_optional_at(self.depth, True), (
            "RestoreNullNode output is not its value made optional"
        )


@dataclass(eq=False)
class CoalesceNode(AbstractLQPNode):
    """`value ?? fallback`: per row of the enclosing context `K`, the first
    `depth` axes, `value` where it is present, otherwise `fallback`. With
    `to_float`, an int taken from either side is converted to a float."""

    value: LQPNode
    fallback: LQPNode
    depth: int
    to_float: bool

    def __post_init__(self) -> None:
        value_type = self.value.output_type
        fallback_type = self.fallback.output_type
        context = self.output_type.cardinality[: self.depth]
        assert value_type.is_optional_at(self.depth), "CoalesceNode value is not optional"
        assert (
            value_type.cardinality[: self.depth] == context
            and fallback_type.cardinality[: self.depth] == context
        ), "CoalesceNode value and fallback do not share the enclosing context"
        assert (
            len(value_type.cardinality)
            == len(fallback_type.cardinality)
            == len(self.output_type.cardinality)
        ), "CoalesceNode value, fallback and output differ in their number of axes"


@dataclass(eq=False)
class HasValueNode(AbstractLQPNode):
    """`has_value(operand)`: per row of the enclosing context `K`, the first
    `depth` axes, whether `operand` is present there."""

    operand: LQPNode
    depth: int

    def __post_init__(self) -> None:
        operand_type = self.operand.output_type
        assert operand_type.is_optional_at(self.depth), "HasValueNode operand is not optional"
        assert self.output_type.cardinality == operand_type.cardinality[: self.depth], (
            "HasValueNode output is not at the operand's enclosing context"
        )


@dataclass(eq=False)
class AssertPresentNode(AbstractLQPNode):
    """`operand!`: `operand` with its value `depth` levels in, one per row of
    the enclosing context `K`, present; null there is an execution error."""

    operand: LQPNode
    depth: int

    def __post_init__(self) -> None:
        operand_type = self.operand.output_type
        assert operand_type.is_optional_at(self.depth), "AssertPresentNode operand is not optional"
        assert self.output_type == operand_type.with_optional_at(self.depth, False), (
            "AssertPresentNode output is not its operand made present"
        )


class GuardKind(Enum):
    """Which rows of its context a GuardNode skips, by its condition there."""

    # The right side of `and`: skipped where the left side is false.
    AND = "and"
    # The right side of `or`: skipped where the left side is true.
    OR = "or"
    # The fallback of `??`: skipped where the value is present.
    COALESCE = "coalesce"
    # A value read in the body of a step on an optional single value:
    # skipped where the step skipped the row.
    STEP = "step"


@dataclass(eq=False)
class GuardNode(AbstractLQPNode):
    """`value`, read in a body that applies to only some rows of its context
    `K`, the first `depth` axes: SKIPPED in the rows `condition` rules out
    (`kind`), so errors from those rows do not propagate (docs/types.md,
    Error propagation). Where `condition` is SKIPPED, so is the result."""

    value: LQPNode
    condition: LQPNode
    depth: int
    kind: GuardKind

    def __post_init__(self) -> None:
        context = self.value.output_type.cardinality[: self.depth]
        assert len(self.value.output_type.cardinality) >= self.depth, (
            "GuardNode value is shorter than its context"
        )
        assert self.condition.output_type.cardinality[: self.depth] == context, (
            "GuardNode condition does not start with its context"
        )
        assert self.output_type == self.value.output_type, "GuardNode output is not its value's"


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
    | SkipNullNode
    | RestoreNullNode
    | CoalesceNode
    | HasValueNode
    | AssertPresentNode
    | GuardNode
)
