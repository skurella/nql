from __future__ import annotations

from dataclasses import dataclass

from nql.functions.kernels import (
    Aggregate,
    AggregateApply,
    BinaryApply,
    BinaryOp,
    Signature,
    UnaryApply,
    UnaryOp,
)
from nql.types import (
    BOOL,
    NqlType,
    PrimitiveType,
    StructType,
    effective_field_type,
    is_optional_at,
    is_optional_from,
    present_at,
    relative_field_type,
    same_element,
    same_type,
)
from nql.types.cardinality import Minted, has_alignment, same_cardinality


@dataclass(eq=False)
class AbstractLQPNode:
    output_type: NqlType


@dataclass(eq=False)
class LiteralNode(AbstractLQPNode):
    value: int | float | str | bool

    def __post_init__(self) -> None:
        assert not self.output_type.optional, "LiteralNode output is optional"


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
    in its fields. Its cardinality is the output's.

    Only a projection without fields may have an input with more axes than
    its output; it then gives one empty struct per row of the output's
    axes. That is the donor for a step whose elements are themselves
    lists. For example, with `t = [[1, 2], [], [3]]` of type `int[][]`,
    `t.{n: count(it)}` projects over `t`'s first axis only, one axis past
    the enclosing context, and gives `[{n: 2}, {n: 0}, {n: 1}]`. Its
    input and the donor for its lifts must be at that one axis: `t` itself
    is at two, and a literal lifted to `t` would be too. So the builder
    takes `ProjectionNode(fields=(), input=t)`, giving `[{}, {}, {}]`, as
    the input of `{n: count(it)}`, whose input and output then have the
    same cardinality."""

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
            if self.fields:
                assert same_cardinality(input_cardinality, output_cardinality), (
                    f"ProjectionNode input {input_cardinality} differs from output "
                    f"{output_cardinality}"
                )
            else:
                assert same_cardinality(
                    input_cardinality[: len(output_cardinality)], output_cardinality
                ), (
                    f"ProjectionNode input {input_cardinality} does not start with output "
                    f"{output_cardinality}"
                )
        assert not self.output_type.optional, "ProjectionNode output struct is optional"
        for name, field in self.fields:
            field_cardinality = field.output_type.cardinality
            assert same_cardinality(
                field_cardinality[: len(output_cardinality)], output_cardinality
            ), (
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
        assert same_cardinality(
            output_cardinality[: len(producer_cardinality)], producer_cardinality
        ), (
            f"FieldAccessNode output {output_cardinality} "
            f"does not start with producer {producer_cardinality}"
        )
        producer_struct = self.producer.output_type.element
        assert isinstance(producer_struct, StructType), "FieldAccessNode producer is not a struct"
        field_type = producer_struct.get_field(self.field_name).field_type
        assert same_type(
            self.output_type, effective_field_type(field_type, self.producer.output_type)
        ), f"FieldAccessNode output is not the effective type of field {self.field_name!r}"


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
        assert same_cardinality(
            producer_cardinality[: self.zip_depth], donor_cardinality[: self.zip_depth]
        ), (
            f"producer {producer_cardinality} and donor {donor_cardinality} "
            f"differ in their first {self.zip_depth} levels"
        )
        assert same_cardinality(
            self.output_type.cardinality, donor_cardinality + producer_cardinality[self.zip_depth :]
        ), (
            f"LiftNode output {self.output_type.cardinality} inconsistent with producer "
            f"{producer_cardinality}, donor {donor_cardinality} and zip_depth {self.zip_depth}"
        )
        assert self.output_type.optional == self.producer.output_type.optional, (
            "LiftNode output element optional differs from its producer's"
        )


@dataclass(eq=False)
class FilterNode(AbstractLQPNode):
    """Selects elements from `input` using a bool predicate, one per row of
    the predicate's cardinality: a prefix of the input's, whose last axis
    is the one filtered. Every other axis of the input is kept; the
    filtered axis gets a fresh alignment because the row set changes."""

    input: LQPNode
    predicate: LQPNode

    def __post_init__(self) -> None:
        input_cardinality = self.input.output_type.cardinality
        predicate_cardinality = self.predicate.output_type.cardinality
        output_cardinality = self.output_type.cardinality
        # The predicate is at a non-empty prefix of the input's axes.
        assert input_cardinality, "FilterNode input has empty cardinality"
        assert predicate_cardinality, "FilterNode predicate has empty cardinality"
        rows = len(predicate_cardinality)
        assert same_cardinality(predicate_cardinality, input_cardinality[:rows]), (
            f"FilterNode predicate at {predicate_cardinality} does not start "
            f"input {input_cardinality}"
        )
        # Every axis but the filtered one, the predicate's last, is kept.
        assert (
            len(output_cardinality) == len(input_cardinality)
            and same_cardinality(output_cardinality[: rows - 1], input_cardinality[: rows - 1])
            and same_cardinality(output_cardinality[rows:], input_cardinality[rows:])
        ), (
            f"FilterNode output {output_cardinality} does not keep the other axes "
            f"of input {input_cardinality}"
        )
        # The filtered axis gets a fresh alignment.
        assert not has_alignment(input_cardinality, output_cardinality[rows - 1].alignment), (
            f"FilterNode output {output_cardinality} does not mint a fresh alignment "
            f"for axis {rows - 1} of input {input_cardinality}"
        )
        input_type = self.input.output_type
        assert self.output_type.optional == input_type.optional, (
            "FilterNode output element optional differs from its input's"
        )
        assert output_cardinality[rows - 1].optional == input_cardinality[rows - 1].optional, (
            "FilterNode output list optional differs from its input's"
        )
        assert not self.predicate.output_type.optional, "FilterNode predicate is optional"
        assert output_cardinality[rows - 1].alignment.origin is Minted.ROWS, (
            "FilterNode output is not minted as rows"
        )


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
        assert same_cardinality(key_cardinality, input_cardinality), (
            f"GroupByNode key at {key_cardinality} differs from input {input_cardinality}"
        )
        assert output_cardinality, "GroupByNode output has empty cardinality"
        context = output_cardinality[:-1]
        assert len(input_cardinality) == len(context) + 1, (
            f"GroupByNode input {input_cardinality} is not one axis past its context {context}"
        )
        assert same_cardinality(input_cardinality[:-1], context), (
            f"GroupByNode input {input_cardinality} is not one axis past its context {context}"
        )
        assert not is_optional_from(self.input.output_type, len(context)), (
            "GroupByNode input is an optional list or has optional elements"
        )
        assert not output_cardinality[-1].optional, "GroupByNode groups list is optional"
        assert not has_alignment(input_cardinality, output_cardinality[-1].alignment), (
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
        assert same_type(
            output_struct.get_field("key").field_type,
            NqlType(self.key.output_type.element, optional=False),
        ), "GroupByNode output key is not its key's element"
        value_type = output_struct.get_field("value").field_type
        value_struct = value_type.element
        assert isinstance(value_struct, StructType) and len(value_type.cardinality) == 1, (
            "GroupByNode output value is not a list of structs"
        )
        value_names = {field_def.name for field_def in value_struct.fields}
        input_value_struct = StructType(
            fields=tuple(
                field_def for field_def in input_struct.fields if field_def.name in value_names
            )
        )
        assert same_element(value_struct, input_value_struct), (
            "GroupByNode output value has fields its input does not, or in another order"
        )
        # The node mints fresh alignments for its groups and its values.
        value_alignment = value_type.cardinality[0].alignment
        assert not has_alignment(output_cardinality, value_alignment) and not has_alignment(
            input_cardinality, value_alignment
        ), (
            f"GroupByNode output value {value_type.cardinality} does not mint a fresh alignment "
            f"(input {input_cardinality}, output {output_cardinality})"
        )
        assert output_cardinality[-1].alignment.origin is Minted.GROUPS, (
            "GroupByNode groups are not minted as groups"
        )
        assert value_alignment.origin is Minted.VALUE, "GroupByNode value is not minted as a value"


@dataclass(eq=False)
class FlattenNode(AbstractLQPNode):
    """Concatenates every axis of `input` past the enclosing context `K` into
    one list, once per row of `K`. `K` is the output's cardinality without
    its last axis; the input has at least two axes past it, and the output
    mints a fresh alignment for the concatenated list."""

    input: LQPNode

    def __post_init__(self) -> None:
        # The element type is kept, and whether it may be null.
        assert same_element(self.output_type.element, self.input.output_type.element), (
            f"FlattenNode output element {self.output_type.element} "
            f"differs from input element {self.input.output_type.element}"
        )
        assert self.output_type.optional == self.input.output_type.optional, (
            "FlattenNode output element optional differs from its input's"
        )
        # The input extends K by at least two axes.
        assert self.output_type.cardinality, "FlattenNode output has empty cardinality"
        context = self.output_type.cardinality[:-1]
        assert len(self.input.output_type.cardinality) >= len(context) + 2 and same_cardinality(
            self.input.output_type.cardinality[: len(context)], context
        ), (
            f"FlattenNode input {self.input.output_type.cardinality} does not have two axes "
            f"past its context {context}"
        )
        # The list at K is present (inner lists past it may be null), and so
        # is the concatenated list.
        assert not is_optional_at(self.input.output_type, len(context)), (
            "FlattenNode input is an optional list"
        )
        assert not self.output_type.cardinality[-1].optional, "FlattenNode output list is optional"
        # The concatenated list has a fresh alignment.
        assert not has_alignment(
            self.input.output_type.cardinality, self.output_type.cardinality[-1].alignment
        ), (
            f"FlattenNode output {self.output_type.cardinality} does not mint a fresh "
            f"alignment (input {self.input.output_type.cardinality})"
        )
        assert self.output_type.cardinality[-1].alignment.origin is Minted.ROWS, (
            "FlattenNode output is not minted as rows"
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
    """`left op right`, through `signature`, the one of `op`'s signatures
    the LQP builder chose: the operands' element types are its parameters,
    and the output's element type is its result."""

    op: BinaryOp
    signature: Signature[BinaryApply]
    left: LQPNode
    right: LQPNode

    def __post_init__(self) -> None:
        # The signature is one of the operator's, takes the operands'
        # elements and types the output.
        assert self.signature in self.op.signatures, (
            f"BinaryExprNode signature {self.signature.parameters} is not one of {self.op.symbol}'s"
        )
        operand_elements = (self.left.output_type.element, self.right.output_type.element)
        assert operand_elements == self.signature.parameters, (
            f"BinaryExprNode signature {self.signature.parameters}"
            f" does not take its operands {operand_elements}"
        )
        assert self.output_type.element == self.signature.result, (
            "BinaryExprNode output element is not its signature's result"
        )
        # The operands and the output share their axes, and the output is
        # optional where an operand is.
        left_cardinality = self.left.output_type.cardinality
        right_cardinality = self.right.output_type.cardinality
        output_cardinality = self.output_type.cardinality
        assert same_cardinality(left_cardinality, right_cardinality) and same_cardinality(
            right_cardinality, output_cardinality
        ), (
            f"BinaryExprNode left {left_cardinality}, right {right_cardinality} "
            f"and output {output_cardinality} differ"
        )
        either_optional = self.left.output_type.optional or self.right.output_type.optional
        assert self.output_type.optional == either_optional, (
            "BinaryExprNode output is not optional exactly where an operand is"
        )


@dataclass(eq=False)
class UnaryExprNode(AbstractLQPNode):
    """`op operand`, through `signature`, the one of `op`'s signatures the
    LQP builder chose: the operand's element type is its parameter, and the
    output's element type is its result."""

    op: UnaryOp
    signature: Signature[UnaryApply]
    operand: LQPNode

    def __post_init__(self) -> None:
        # The signature is one of the operator's, takes the operand's
        # element and types the output.
        assert self.signature in self.op.signatures, (
            f"UnaryExprNode signature {self.signature.parameters} is not one of {self.op.symbol}'s"
        )
        operand_elements = (self.operand.output_type.element,)
        assert operand_elements == self.signature.parameters, (
            f"UnaryExprNode signature {self.signature.parameters}"
            f" does not take its operand {operand_elements}"
        )
        assert self.output_type.element == self.signature.result, (
            "UnaryExprNode output element is not its signature's result"
        )
        # The output keeps the operand's axes and whether it is optional.
        operand_cardinality = self.operand.output_type.cardinality
        output_cardinality = self.output_type.cardinality
        assert same_cardinality(operand_cardinality, output_cardinality), (
            f"UnaryExprNode operand {operand_cardinality} differs from output {output_cardinality}"
        )
        assert self.output_type.optional == self.operand.output_type.optional, (
            "UnaryExprNode output element optional differs from its operand's"
        )


@dataclass(eq=False)
class AggregateNode(AbstractLQPNode):
    """Reduces `operand` along its first axis past the aggregate's
    enclosing context `K`. `output_type.cardinality` is `K`, and the
    operand's cardinality starts with `K` and is longer; any axes past the
    folded one belong to its elements. `signature` is the one the `function`
    declares for an element (`signature_for`), and gives the output's type
    per row of `K`."""

    function: Aggregate
    signature: Signature[AggregateApply]
    operand: LQPNode

    def __post_init__(self) -> None:
        operand_cardinality = self.operand.output_type.cardinality
        output_cardinality = self.output_type.cardinality
        assert len(output_cardinality) < len(operand_cardinality) and same_cardinality(
            operand_cardinality[: len(output_cardinality)], output_cardinality
        ), (
            f"AggregateNode output {output_cardinality} "
            f"is not a strict prefix of operand {operand_cardinality}"
        )
        depth = len(output_cardinality)
        operand_type = self.operand.output_type
        assert not is_optional_at(operand_type, depth), "AggregateNode folds an optional list"
        # The function declares the signature for one element, which types
        # the output.
        element = relative_field_type(operand_type, operand_cardinality[: depth + 1])
        match self.function.signature_for(element):
            case Signature() as signature:
                assert signature == self.signature, (
                    f"AggregateNode signature {self.signature.parameters} is not the one"
                    f" {self.function.name} declares for {element}: {signature.parameters}"
                )
                result_type = self.function.result_type(signature)
                output_per_row = NqlType(
                    self.output_type.element, optional=self.output_type.optional
                )
                assert same_type(output_per_row, result_type), (
                    f"AggregateNode output {self.output_type} is not what"
                    f" {self.function.name} gives: {result_type}"
                )
            case str(message):
                raise AssertionError(f"AggregateNode {self.function.name}: {message}")


@dataclass(eq=False)
class CastNode(AbstractLQPNode):
    """Each element of `operand`, at every level of its lists, converted to
    `target`, the type of one element, through the conversion the type
    catalog declares from the operand's element type to `target`'s. The
    output keeps the operand's axes, so a null list gives null; a null
    element gives null, which the output admits where it is optional. A
    value that does not convert gives an error value. `cast_if`, a cast that
    gives null instead, comes with explicit casts (docs/2026-12-05 type
    catalog and casts.md); the builder inserts implicit casts, with
    `cast_if` false and a target optional where the operand's element
    is."""

    operand: LQPNode
    target: NqlType
    cast_if: bool

    def __post_init__(self) -> None:
        operand_type = self.operand.output_type
        assert not self.cast_if, "CastNode cast_if comes with explicit casts"
        # The target is one primitive element, and so is the operand's.
        assert self.target.cardinality == (), "CastNode target has list levels"
        assert isinstance(self.target.element, PrimitiveType), "CastNode target is not a primitive"
        assert isinstance(operand_type.element, PrimitiveType), (
            "CastNode operand element is not a primitive"
        )
        # The output is the target after the operand's axes.
        assert same_cardinality(self.output_type.cardinality, operand_type.cardinality), (
            f"CastNode output {self.output_type.cardinality} differs from operand "
            f"{operand_type.cardinality}"
        )
        assert self.output_type.element == self.target.element, (
            "CastNode output element is not its target"
        )
        assert self.output_type.optional == self.target.optional, (
            "CastNode output element optional differs from its target's"
        )
        # A target that is not optional needs an element that is not
        # (decision 5).
        if not self.target.optional:
            assert not operand_type.optional, "CastNode casts an optional element to a present one"


@dataclass(eq=False)
class CoalesceNode(AbstractLQPNode):
    """`value ?? fallback`: per row of the enclosing context `K`, `value`
    where it is present, otherwise `fallback`. Both are one value per row
    of `K`, of the same element type: the builder casts a side whose element
    converts to the other's."""

    value: LQPNode
    fallback: LQPNode

    def __post_init__(self) -> None:
        value_type = self.value.output_type
        fallback_type = self.fallback.output_type
        cardinality = self.output_type.cardinality
        assert value_type.optional, "CoalesceNode value is not optional"
        assert same_cardinality(value_type.cardinality, cardinality) and same_cardinality(
            fallback_type.cardinality, cardinality
        ), "CoalesceNode value, fallback and output differ in cardinality"
        assert self.output_type.optional == fallback_type.optional, (
            "CoalesceNode output element optional differs from its fallback's"
        )
        # The output element is each side's.
        element = self.output_type.element
        for side in (value_type.element, fallback_type.element):
            assert same_element(element, side), (
                "CoalesceNode output element differs from its value's and fallback's"
            )


@dataclass(eq=False)
class HasValueNode(AbstractLQPNode):
    """`has_value(operand)`: per row of the enclosing context `K`, whether
    `operand` is present there. `K` is the output's cardinality; the operand
    is one value or one list per row of `K`."""

    operand: LQPNode

    def __post_init__(self) -> None:
        operand_type = self.operand.output_type
        depth = len(self.output_type.cardinality)
        assert is_optional_at(operand_type, depth), "HasValueNode operand is not optional"
        assert same_cardinality(self.output_type.cardinality, operand_type.cardinality[:depth]), (
            "HasValueNode output is not at the operand's enclosing context"
        )
        assert self.output_type.element == BOOL, "HasValueNode output is not bool"
        assert not self.output_type.optional, "HasValueNode output is optional"


@dataclass(eq=False)
class AssertPresentNode(AbstractLQPNode):
    """`operand!`: `operand` with its value `depth` levels in, one value or
    one list per row of the enclosing context `K`, present; null there is
    an execution error."""

    operand: LQPNode
    depth: int

    def __post_init__(self) -> None:
        operand_type = self.operand.output_type
        assert 0 <= self.depth <= len(operand_type.cardinality), (
            f"AssertPresentNode depth {self.depth} is past its operand's cardinality"
        )
        assert is_optional_at(operand_type, self.depth), "AssertPresentNode operand is not optional"
        assert same_type(self.output_type, present_at(operand_type, self.depth)), (
            "AssertPresentNode output is not its operand made present"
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
    | CastNode
    | CoalesceNode
    | HasValueNode
    | AssertPresentNode
)
