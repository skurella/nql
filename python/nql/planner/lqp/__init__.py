from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass
from typing import Any

from nql.functions.kernels import (
    AggregateSignature,
    BinaryApply,
    BinaryOp,
    UnaryApply,
    UnaryOp,
)
from nql.functions.signatures import Signature
from nql.types import default_catalog
from nql.types.alignments import alignments_of, first_lists
from nql.types.cardinality import (
    Minted,
    has_alignment,
    same_alignment,
    same_axis,
    same_cardinality,
)
from nql.types.element import BOOL, StructType
from nql.types.type import (
    NqlType,
    common_type,
    effective_field_type,
    is_optional_at,
    is_optional_from,
    present_at,
    relative_field_type,
    same_element,
    same_type,
)
from nql.values import Value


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
class ListLiteralNode(AbstractLQPNode):
    """A list literal `[e1, e2, ...]`: per row of the enclosing context `K`,
    the list of its elements' values, in the written order. `depth` is the
    length of `K`, and every element starts with `K`. The output is at `K`,
    then the list's own axis, then the elements' axes past `K`. Its type
    past the list's axis is the elements' common type: optional wherever one
    of them is. The node mints a fresh alignment for every axis past `K`,
    those inside struct fields included, since the elements' own alignments
    differ."""

    elements: tuple[LQPNode, ...]
    depth: int

    def __post_init__(self) -> None:
        output_cardinality = self.output_type.cardinality
        assert self.elements, "ListLiteralNode has no elements"
        assert 0 <= self.depth < len(output_cardinality), (
            f"ListLiteralNode depth {self.depth} leaves no list axis in {output_cardinality}"
        )

        # Every element starts with `K`.
        context = output_cardinality[: self.depth]
        for element in self.elements:
            assert same_cardinality(element.output_type.cardinality[: self.depth], context), (
                f"ListLiteralNode element at {element.output_type.cardinality} "
                f"does not start with its context {context}"
            )
        element_types = [
            relative_field_type(element.output_type, context) for element in self.elements
        ]
        common = common_type(element_types, Minted.LITERAL)
        assert common is not None, "ListLiteralNode elements have no common type"

        # The list itself is present, and holds the elements' common type.
        assert not output_cardinality[self.depth].optional, "ListLiteralNode list is optional"
        output_element_type = relative_field_type(
            self.output_type, output_cardinality[: self.depth + 1]
        )
        assert same_type(output_element_type, common, alignments=False), (
            "ListLiteralNode output is not its elements' common type"
        )

        # Every alignment past `K` is minted here, each for one axis.
        minted = [output_cardinality[self.depth].alignment, *alignments_of(output_element_type)]
        for index, alignment in enumerate(minted):
            for other in minted[index + 1 :]:
                assert not same_alignment(alignment, other), (
                    "ListLiteralNode mints one alignment for two axes"
                )
            assert alignment.origin is Minted.LITERAL, (
                "ListLiteralNode axis is not minted as literal"
            )
            for element in self.elements:
                element_alignments = alignments_of(element.output_type)
                assert not any(same_alignment(alignment, other) for other in element_alignments), (
                    "ListLiteralNode does not mint a fresh alignment"
                )


@dataclass(eq=False)
class FieldAccessNode(AbstractLQPNode):
    """Reads one field of a complex-typed producer. Appears wherever a
    consumer crosses an operator boundary to destructure a complex value
    (per docs/implementation/lqp.md). Sibling refs inside a struct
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
class SortNode(AbstractLQPNode):
    """Reorders the immediate elements of `input` by `key`, one key per
    element, once per row of the enclosing context `K`. `input` is at
    `(K…, A, R…)`: its elements are on axis `A`, and are lists when `R…` is
    not empty. `key` is at `(K…, A)`. The output keeps the elements, whole,
    at `(K…, A', R…)`, minting a fresh alignment `A'` for the sorted list,
    since it no longer zips with `input`."""

    input: LQPNode
    key: LQPNode
    # The Python sort key for the key's values, from its type's ordering
    # (`kernels.sort_key`).
    sort_key: Callable[[Value], Any]

    def __post_init__(self) -> None:
        input_cardinality = self.input.output_type.cardinality
        key_cardinality = self.key.output_type.cardinality
        output_cardinality = self.output_type.cardinality
        assert key_cardinality, "SortNode key has empty cardinality"
        depth = len(key_cardinality)
        # The key is one value per immediate element of `input`.
        assert same_cardinality(key_cardinality, input_cardinality[:depth]), (
            f"SortNode key at {key_cardinality} is not one per element of {input_cardinality}"
        )
        # The output is `input` with its element axis replaced.
        assert len(output_cardinality) == len(input_cardinality), (
            f"SortNode output {output_cardinality} differs in depth from {input_cardinality}"
        )
        assert same_cardinality(output_cardinality[: depth - 1], key_cardinality[:-1]), (
            f"SortNode output {output_cardinality} has another context than its key"
        )
        assert same_cardinality(output_cardinality[depth:], input_cardinality[depth:]), (
            f"SortNode output {output_cardinality} changes the axes inside its elements"
        )
        assert not any(axis.optional for axis in input_cardinality[depth - 1 :]), (
            "SortNode input is an optional list or a list of optional lists"
        )
        assert same_element(self.output_type.element, self.input.output_type.element), (
            "SortNode output element differs from its input's"
        )
        assert self.output_type.optional == self.input.output_type.optional
        sorted_axis = output_cardinality[depth - 1]
        assert not sorted_axis.optional, "SortNode output list is optional"
        assert not has_alignment(input_cardinality, sorted_axis.alignment), (
            f"SortNode output {output_cardinality} does not mint a fresh alignment "
            f"(input {input_cardinality})"
        )
        assert sorted_axis.alignment.origin is Minted.ROWS, "SortNode output is not minted as rows"


@dataclass(eq=False)
class PrefixNode(AbstractLQPNode):
    """For each element of `input`'s last axis, the list of `input`'s values
    from the first element up to and including it, once per row of the
    enclosing context `K`. `input` is at `(K…, A)`, one axis past `K`; the
    output is at `(K…, A, P)`, with the input's element type and a fresh
    alignment `P` for each prefix."""

    input: LQPNode

    def __post_init__(self) -> None:
        input_cardinality = self.input.output_type.cardinality
        output_cardinality = self.output_type.cardinality
        assert input_cardinality, "PrefixNode input has empty cardinality"
        assert len(output_cardinality) == len(input_cardinality) + 1 and same_cardinality(
            output_cardinality[:-1], input_cardinality
        ), f"PrefixNode output {output_cardinality} does not extend input {input_cardinality}"
        assert not input_cardinality[-1].optional, "PrefixNode input list is optional"
        assert same_element(self.output_type.element, self.input.output_type.element), (
            "PrefixNode output element differs from its input's"
        )
        assert self.output_type.optional == self.input.output_type.optional
        assert not output_cardinality[-1].optional, "PrefixNode prefix list is optional"
        assert not has_alignment(input_cardinality, output_cardinality[-1].alignment), (
            "PrefixNode does not mint a fresh alignment for its prefixes"
        )
        assert output_cardinality[-1].alignment.origin is Minted.ROWS, (
            "PrefixNode prefixes are not minted as rows"
        )


@dataclass(eq=False)
class DirectionNode(AbstractLQPNode):
    """`desc(input)` or `asc(input)`: `input`'s values unchanged, the
    direction of its last axis set (`Axis.descending`), which `sort` reads."""

    input: LQPNode
    descending: bool

    def __post_init__(self) -> None:
        input_type = self.input.output_type
        output_cardinality = self.output_type.cardinality
        assert input_type.cardinality, "DirectionNode input has empty cardinality"
        assert same_type(self.output_type, input_type), (
            f"DirectionNode output {self.output_type} differs from its input {input_type}"
        )
        assert output_cardinality[-1].descending == self.descending, (
            "DirectionNode output's last axis does not have its direction"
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
    """`left op right`, through `signature`, the one of the operator's
    signatures the LQP builder chose (the operator is its `declared_by`):
    the operands' element types are its parameters, and the output's
    element type is its result."""

    signature: Signature[BinaryOp, BinaryApply]
    left: LQPNode
    right: LQPNode

    def __post_init__(self) -> None:
        # The signature is one of the operator's, takes the operands'
        # elements and types the output.
        operator = self.signature.declared_by
        assert any(signature is self.signature for signature in operator.signatures), (
            f"BinaryExprNode signature {self.signature.parameters} is not one of {operator.name}'s"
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
    """`op operand`, through `signature`, the one of the operator's
    signatures the LQP builder chose (the operator is its `declared_by`):
    the operand's element type is its parameter, and the output's element
    type is its result."""

    signature: Signature[UnaryOp, UnaryApply]
    operand: LQPNode

    def __post_init__(self) -> None:
        # The signature is one of the operator's, takes the operand's
        # element and types the output.
        operator = self.signature.declared_by
        assert any(signature is self.signature for signature in operator.signatures), (
            f"UnaryExprNode signature {self.signature.parameters} is not one of {operator.name}'s"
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
    enclosing context `K`, once per row of `K`. The operand's cardinality
    starts with `K` and is longer; any axes past the folded one belong to
    its elements. `signature` is its aggregate's (`declared_by`) for those
    elements (`signature_for`). The output's cardinality starts with `K`
    too, and its type per row of `K` is the signature's `result`, which may
    be a list (`single`), whose axes then follow `K`. The result's first
    lists (`first_lists`) leave the rows of the folded list they were in, so
    the node mints a fresh alignment for each, one per alignment they had;
    what is inside them keeps its alignments."""

    signature: AggregateSignature
    operand: LQPNode

    @property
    def context_depth(self) -> int:
        """The length of `K`: the output's and the operand's cardinalities
        agree up to there. Past it the operand has the folded axis, and the
        output the result's own axes, if any, whose first is fresh."""
        output_cardinality = self.output_type.cardinality
        operand_cardinality = self.operand.output_type.cardinality
        pairs = zip(output_cardinality, operand_cardinality, strict=False)
        for depth, (output_axis, operand_axis) in enumerate(pairs):
            if not same_axis(output_axis, operand_axis):
                return depth
        return min(len(output_cardinality), len(operand_cardinality))

    def __post_init__(self) -> None:
        operand_type = self.operand.output_type
        operand_cardinality = operand_type.cardinality
        # The operand has a list past `K` to fold, which is not optional.
        depth = self.context_depth
        assert depth < len(operand_cardinality), (
            f"AggregateNode output {self.output_type.cardinality} "
            f"leaves nothing of operand {operand_cardinality} to fold"
        )
        assert not is_optional_at(operand_type, depth), "AggregateNode folds an optional list"

        # The signature is for the folded list's elements, and its result is
        # the output per row of `K` apart from alignments. Whether it is the
        # right signature for them is its aggregate's typing
        # (`signature_for`), not re-checked.
        element = relative_field_type(operand_type, operand_cardinality[: depth + 1])
        assert same_type(self.signature.element, element, alignments=False), (
            f"AggregateNode signature is for {self.signature.element}, but the"
            f" folded list's elements are {element}"
        )
        result = self.signature.result
        output_per_row = relative_field_type(self.output_type, self.output_type.cardinality[:depth])
        assert same_type(output_per_row, result, alignments=False), (
            f"AggregateNode output {self.output_type} is not its signature's result: {result}"
        )

        # What is inside each first list of the result keeps its alignments.
        before = first_lists(result)
        after = first_lists(output_per_row)
        for old, new in zip(before, after, strict=True):
            assert same_type(
                relative_field_type(new, new.cardinality[:1]),
                relative_field_type(old, old.cardinality[:1]),
            ), "AggregateNode changes an alignment inside a first list"

        # Each first list has an alignment minted here, as picked.
        old_alignments = [old.cardinality[0].alignment for old in before]
        new_alignments = [new.cardinality[0].alignment for new in after]
        operand_alignments = alignments_of(operand_type)
        for alignment in new_alignments:
            assert not any(same_alignment(alignment, other) for other in operand_alignments), (
                "AggregateNode does not mint a fresh alignment"
            )
            assert alignment.origin is Minted.PICKED, "AggregateNode list is not minted as picked"

        # Every other alignment of the output is the operand's.
        for alignment in alignments_of(output_per_row):
            if any(same_alignment(alignment, new) for new in new_alignments):
                continue
            assert any(same_alignment(alignment, other) for other in operand_alignments), (
                "AggregateNode output has an alignment that is neither its operand's"
                " nor minted here"
            )

        # Two first lists share one exactly where they shared one.
        for index in range(len(before)):
            for other in range(index + 1, len(before)):
                shared = same_alignment(old_alignments[index], old_alignments[other])
                share = same_alignment(new_alignments[index], new_alignments[other])
                assert share == shared, (
                    "AggregateNode first lists do not share alignments as the result's do"
                )


@dataclass(eq=False)
class CoalesceNode(AbstractLQPNode):
    """`value ?? fallback`: per row of the enclosing context `K`, `value`
    where it is present, otherwise `fallback`. Both are one value per row
    of `K`. With `to_float`, an int taken from either side becomes a
    float."""

    value: LQPNode
    fallback: LQPNode
    to_float: bool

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
        # The output element is each side's, or float where one side is int
        # and the other float, and then `to_float` converts the int.
        element = self.output_type.element
        sides = (value_type.element, fallback_type.element)
        match element, sides:
            case default_catalog.FLOAT, (
                (default_catalog.INT, default_catalog.FLOAT)
                | (default_catalog.FLOAT, default_catalog.INT)
            ):
                assert self.to_float, "CoalesceNode converts an int without to_float"
            case _:
                assert all(same_element(element, side) for side in sides), (
                    "CoalesceNode output element differs from its value's and fallback's"
                )
                assert not self.to_float, "CoalesceNode has to_float with nothing to convert"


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
    | ListLiteralNode
    | ProjectionNode
    | FieldAccessNode
    | LiftNode
    | FilterNode
    | GroupByNode
    | FlattenNode
    | SortNode
    | PrefixNode
    | DirectionNode
    | BinaryExprNode
    | UnaryExprNode
    | AggregateNode
    | ScanNode
    | CoalesceNode
    | HasValueNode
    | AssertPresentNode
)
