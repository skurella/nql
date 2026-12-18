from __future__ import annotations

from dataclasses import dataclass

from nql.functions.kernels import (
    AggregateCallSignature,
    ScalarCallSignature,
)
from nql.types.alignments import alignments_of, first_lists
from nql.types.cardinality import (
    Minted,
    has_alignment,
    same_alignment,
    same_axis,
    same_cardinality,
)
from nql.types.catalog import Conversion
from nql.types.element import BOOL, TYPE, StructType
from nql.types.type import (
    NqlType,
    cardinality_of,
    common_type,
    effective_field_type,
    element_kind,
    element_of,
    is_optional_at,
    optional_at,
    relative_field_type,
    same_kind,
    same_type,
    strip,
)
from nql.values import Scalar, TypeValue


@dataclass(eq=False)
class AbstractLQPNode:
    output_type: NqlType


@dataclass(eq=False)
class LiteralNode(AbstractLQPNode):
    """One value: a literal, such as `3`, or the type a type name names,
    such as `int`."""

    value: Scalar | TypeValue

    def __post_init__(self) -> None:
        assert not element_of(self.output_type).optional, "LiteralNode output is optional"
        holds_a_type = isinstance(self.value, TypeValue)
        has_type_type = element_kind(self.output_type) == TYPE
        assert holds_a_type == has_type_type, (
            f"LiteralNode {self.value!r} does not have type {element_kind(self.output_type)}"
        )


@dataclass(eq=False)
class StructNode(AbstractLQPNode):
    """A struct `{...}`: one struct per row of its cardinality `K`, from the
    values its fields have in that row. Built for a struct literal, the
    struct of a struct projection and a function argument's struct. Every
    field starts with `K`. A struct without fields has nothing to give its
    rows, so it is one struct, at `K = ()`; the builder lifts it to a longer
    context, as it lifts a literal."""

    fields: tuple[tuple[str, LQPNode], ...]

    @staticmethod
    def empty() -> StructNode:
        """The struct `{}`."""
        return StructNode(output_type=NqlType(StructType(fields=()), optional=False), fields=())

    def __post_init__(self) -> None:
        output_cardinality = cardinality_of(self.output_type)
        if not self.fields:
            assert not output_cardinality, (
                f"a struct without fields is one struct, not one per row of {output_cardinality}"
            )
        assert not element_of(self.output_type).optional, "StructNode output struct is optional"
        for name, field in self.fields:
            field_cardinality = cardinality_of(field.output_type)
            assert same_cardinality(
                field_cardinality[: len(output_cardinality)], output_cardinality
            ), (
                f"StructNode field {name!r} at {field_cardinality} "
                f"does not start with output {output_cardinality}"
            )


@dataclass(eq=False)
class ProjectionNode(AbstractLQPNode):
    """A projection step, `input.(value)` or `input.{...}`: one value per row
    of the first `depth` axes of `input`, the value `value` has in that row.
    `value` is built once per row of those axes, the enclosing context `K`
    of its body, so its cardinality starts with `K`, and the output is
    `value`'s type. For `x.{...}`, `value` is the struct's `StructNode`.

    `input` has more axes than `depth` when the step's elements are
    themselves lists. For example, with `t = [[1, 2], [], [3]]` of type
    `int[][]`, `t->{n: count(it)}` projects over `t`'s first axis only and
    gives `[{n: 2}, {n: 0}, {n: 1}]`: its depth is 1.

    Where `input`'s row is null the output is null, whatever `value` holds
    there (docs/language/optional-values.md). So where `input` is optional
    at `depth`, one optional value per row or a list's optional element, the
    output is `value`'s type made optional, and the builder builds `value`
    over `input!`."""

    input: LQPNode
    value: LQPNode
    depth: int

    def __post_init__(self) -> None:
        input_cardinality = cardinality_of(self.input.output_type)
        value_cardinality = cardinality_of(self.value.output_type)
        assert self.depth <= len(input_cardinality), (
            f"ProjectionNode depth {self.depth} is past its input's cardinality"
        )
        context = input_cardinality[: self.depth]
        assert same_cardinality(value_cardinality[: self.depth], context), (
            f"ProjectionNode value at {value_cardinality} does not start with its input's "
            f"first {self.depth} axes {context}"
        )
        output = self.value.output_type
        if is_optional_at(self.input.output_type, self.depth):
            output = optional_at(output, self.depth)
        assert same_type(self.output_type, output), (
            "ProjectionNode output is not its value's type, made optional where its input is"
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
        output_cardinality = cardinality_of(self.output_type)
        assert self.elements, "ListLiteralNode has no elements"
        assert 0 <= self.depth < len(output_cardinality), (
            f"ListLiteralNode depth {self.depth} leaves no list axis in {output_cardinality}"
        )

        # Every element starts with `K`.
        context = output_cardinality[: self.depth]
        for element in self.elements:
            assert same_cardinality(cardinality_of(element.output_type)[: self.depth], context), (
                f"ListLiteralNode element at {cardinality_of(element.output_type)} "
                f"does not start with its context {context}"
            )
        element_types = [
            relative_field_type(element.output_type, context) for element in self.elements
        ]
        common = common_type(element_types, Minted.LITERAL)
        assert common is not None, "ListLiteralNode elements have no common type"

        # The list itself is present, and holds the elements' common type.
        assert not output_cardinality[self.depth].optional, "ListLiteralNode list is optional"
        output_element_type = strip(self.output_type, self.depth + 1)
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
        producer_cardinality = cardinality_of(self.producer.output_type)
        output_cardinality = cardinality_of(self.output_type)
        assert same_cardinality(
            output_cardinality[: len(producer_cardinality)], producer_cardinality
        ), (
            f"FieldAccessNode output {output_cardinality} "
            f"does not start with producer {producer_cardinality}"
        )
        producer_struct = element_kind(self.producer.output_type)
        assert isinstance(producer_struct, StructType), "FieldAccessNode producer is not a struct"
        field_type = producer_struct.get_field(self.field_name).field_type
        assert same_type(
            self.output_type, effective_field_type(field_type, self.producer.output_type)
        ), f"FieldAccessNode output is not the effective type of field {self.field_name!r}"


@dataclass(eq=False)
class LiftNode(AbstractLQPNode):
    """Materializes a producer at the first `depth` levels of `donor`'s
    cardinality, followed by the producer's levels past `zip_depth`.

    The first `zip_depth` levels of producer and donor are paired (zipped);
    the producer is repeated (broadcast) over the donor's next levels, up to
    `depth`. The executor reads only the donor value's lengths; the donor's
    data is otherwise irrelevant to the lifted result.
    """

    producer: LQPNode
    donor: LQPNode
    zip_depth: int
    depth: int

    def __post_init__(self) -> None:
        producer_cardinality = cardinality_of(self.producer.output_type)
        donor_cardinality = cardinality_of(self.donor.output_type)[: self.depth]
        assert self.depth <= len(cardinality_of(self.donor.output_type)), (
            f"LiftNode depth {self.depth} is past its donor's cardinality"
        )
        assert 0 <= self.zip_depth < self.depth, (
            f"zip_depth {self.zip_depth} leaves no donor level to add to {donor_cardinality}"
        )
        assert same_cardinality(
            producer_cardinality[: self.zip_depth], donor_cardinality[: self.zip_depth]
        ), (
            f"producer {producer_cardinality} and donor {donor_cardinality} "
            f"differ in their first {self.zip_depth} levels"
        )
        assert same_cardinality(
            cardinality_of(self.output_type),
            donor_cardinality + producer_cardinality[self.zip_depth :],
        ), (
            f"LiftNode output {cardinality_of(self.output_type)} inconsistent with producer "
            f"{producer_cardinality}, donor {donor_cardinality} and zip_depth {self.zip_depth}"
        )
        assert (
            element_of(self.output_type).optional == element_of(self.producer.output_type).optional
        ), "LiftNode output element optional differs from its producer's"


@dataclass(eq=False)
class FilterNode(AbstractLQPNode):
    """Selects elements from `input` using a bool predicate, one per row of
    the predicate's cardinality: a prefix of the input's, whose last axis
    is the one filtered. Every other axis of the input is kept; the
    filtered axis gets a fresh alignment because the row set changes."""

    input: LQPNode
    predicate: LQPNode

    def __post_init__(self) -> None:
        input_cardinality = cardinality_of(self.input.output_type)
        predicate_cardinality = cardinality_of(self.predicate.output_type)
        output_cardinality = cardinality_of(self.output_type)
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
        assert element_of(self.output_type).optional == element_of(input_type).optional, (
            "FilterNode output element optional differs from its input's"
        )
        assert output_cardinality[rows - 1].optional == input_cardinality[rows - 1].optional, (
            "FilterNode output list optional differs from its input's"
        )
        assert not element_of(self.predicate.output_type).optional, (
            "FilterNode predicate is optional"
        )
        assert output_cardinality[rows - 1].alignment.origin is Minted.ROWS, (
            "FilterNode output is not minted as rows"
        )


@dataclass(eq=False)
class GroupByNode(AbstractLQPNode):
    """Partitions `input` rows by `key`, one key struct per row of `input`.
    Each output row is `{key, value}`: the group's key struct, and `value`,
    a nested table of the group's rows. The node's
    `output_type` is load-bearing: `value` rows keep exactly the input fields
    listed by `value`'s type, which `group`'s declaration decides.

    The groups are formed once per row of the enclosing context `K`, the
    output's cardinality without its last axis, from the rows on `input`'s
    one axis past `K`. The output mints a fresh alignment for its groups."""

    input: LQPNode
    key: LQPNode

    def __post_init__(self) -> None:
        input_cardinality = cardinality_of(self.input.output_type)
        key_cardinality = cardinality_of(self.key.output_type)
        output_cardinality = cardinality_of(self.output_type)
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
        assert not element_of(self.input.output_type).optional, (
            "GroupByNode input has optional elements"
        )
        assert output_cardinality[-1].optional == input_cardinality[-1].optional, (
            "GroupByNode groups list is not optional exactly where its input's is"
        )
        assert not has_alignment(input_cardinality, output_cardinality[-1].alignment), (
            f"GroupByNode output {output_cardinality} does not mint a fresh alignment "
            f"for its groups (input {input_cardinality})"
        )
        # Each output row is `{key, value}`: the group's key struct, and its
        # rows with input fields only, in input order.
        input_struct = element_kind(self.input.output_type)
        output_struct = element_kind(self.output_type)
        assert isinstance(input_struct, StructType), "GroupByNode input is not a struct"
        assert isinstance(output_struct, StructType), "GroupByNode output is not a struct"
        output_names = [field_def.name for field_def in output_struct.fields]
        assert output_names == ["key", "value"], (
            f"GroupByNode output fields {output_names} are not ['key', 'value']"
        )
        assert same_type(
            output_struct.get_field("key").field_type,
            NqlType(element_kind(self.key.output_type), optional=False),
        ), "GroupByNode output key is not its key's element"
        value_type = output_struct.get_field("value").field_type
        value_struct = element_kind(value_type)
        assert isinstance(value_struct, StructType) and len(cardinality_of(value_type)) == 1, (
            "GroupByNode output value is not a list of structs"
        )
        value_names = {field_def.name for field_def in value_struct.fields}
        input_value_struct = StructType(
            fields=tuple(
                field_def for field_def in input_struct.fields if field_def.name in value_names
            )
        )
        assert same_kind(value_struct, input_value_struct), (
            "GroupByNode output value has fields its input does not, or in another order"
        )
        # The node mints fresh alignments for its groups and its values.
        value_alignment = cardinality_of(value_type)[0].alignment
        assert not has_alignment(output_cardinality, value_alignment) and not has_alignment(
            input_cardinality, value_alignment
        ), (
            f"GroupByNode output value {cardinality_of(value_type)} does not mint a fresh "
            f"alignment (input {input_cardinality}, output {output_cardinality})"
        )
        assert output_cardinality[-1].alignment.origin is Minted.GROUPS, (
            "GroupByNode groups are not minted as groups"
        )
        assert value_alignment.origin is Minted.VALUE, "GroupByNode value is not minted as a value"


@dataclass(eq=False)
class FlattenNode(AbstractLQPNode):
    """Joins the first `joined_depth` axes of `input` past the enclosing
    context `K`, at least two, into one list, once per row of `K`. The
    output is at `K`, then the joined list's axis, which has a fresh
    alignment, then the input's axes past the joined ones, if any, which
    are kept.

    The function `flatten` builds a node that joins every axis past `K`. A
    `->` step whose result is a list builds one that joins two."""

    input: LQPNode

    @property
    def context_depth(self) -> int:
        """The length of `K`: the output's and the input's cardinalities agree
        up to the joined list's axis, whose alignment is fresh."""
        output_cardinality = cardinality_of(self.output_type)
        input_cardinality = cardinality_of(self.input.output_type)
        pairs = zip(output_cardinality, input_cardinality, strict=False)
        for depth, (output_axis, input_axis) in enumerate(pairs):
            if not same_alignment(output_axis.alignment, input_axis.alignment):
                return depth
        raise AssertionError(
            f"FlattenNode output {output_cardinality} has no joined axis "
            f"(input {input_cardinality})"
        )

    @property
    def joined_depth(self) -> int:
        """How many axes of the input are joined into one."""
        input_depth = len(cardinality_of(self.input.output_type))
        output_depth = len(cardinality_of(self.output_type))
        return input_depth - output_depth + 1

    def __post_init__(self) -> None:
        input_type = self.input.output_type
        input_cardinality = cardinality_of(input_type)
        output_cardinality = cardinality_of(self.output_type)
        depth = self.context_depth

        # The output keeps `K`, whose alignments agree by `context_depth`, and
        # joins at least two axes past it.
        assert same_cardinality(output_cardinality[:depth], input_cardinality[:depth]), (
            f"FlattenNode output {output_cardinality} is not optional in its context "
            f"exactly where its input {input_cardinality} is"
        )
        assert self.joined_depth >= 2, (
            f"FlattenNode input {input_cardinality} does not have two axes to join "
            f"in output {output_cardinality}"
        )

        # What is under the joined axes is kept: the axes past them and the
        # element, and whether each may be null.
        assert same_type(
            strip(self.output_type, depth + 1), strip(input_type, depth + self.joined_depth)
        ), "FlattenNode output does not keep what its joined lists hold"

        # The joined list is optional exactly where the list at K is;
        # inner lists past it may be null.
        assert output_cardinality[depth].optional == is_optional_at(input_type, depth), (
            "FlattenNode output list is not optional exactly where its input's is"
        )

        # The joined list has a fresh alignment.
        assert not has_alignment(input_cardinality, output_cardinality[depth].alignment), (
            f"FlattenNode output {output_cardinality} does not mint a fresh "
            f"alignment (input {input_cardinality})"
        )
        assert output_cardinality[depth].alignment.origin is Minted.ROWS, (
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
class FunctionNode(AbstractLQPNode):
    """A call of a scalar function, such as `left + right` or `-operand`,
    through `signature`, the call signature of one of the function's
    signatures that the LQP builder chose (the function is its
    `declared_by`): the arguments' element types are its parameters, and the
    output's element type is its result."""

    signature: ScalarCallSignature
    arguments: tuple[LQPNode, ...]

    def __post_init__(self) -> None:
        assert self.arguments, "FunctionNode has no arguments"

        # The signature is one of the function's, takes the arguments'
        # elements and types the output.
        function = self.signature.declared_by
        assert any(signature is self.signature.declared for signature in function.signatures), (
            f"FunctionNode signature {self.signature.declared.parameter_patterns}"
            f" is not one of {function.name}'s"
        )
        argument_elements = tuple(element_kind(argument.output_type) for argument in self.arguments)
        parameter_kinds = tuple(
            element_kind(parameter_type) for parameter_type in self.signature.parameter_types
        )
        assert argument_elements == parameter_kinds, (
            f"FunctionNode signature {self.signature.parameter_types}"
            f" does not take its arguments {argument_elements}"
        )
        assert element_kind(self.output_type) == element_kind(self.signature.result), (
            "FunctionNode output element is not its signature's result"
        )

        # The arguments and the output share their axes, and the output is
        # optional where an argument is.
        output_cardinality = cardinality_of(self.output_type)
        for index, argument in enumerate(self.arguments):
            argument_cardinality = cardinality_of(argument.output_type)
            assert same_cardinality(argument_cardinality, output_cardinality), (
                f"FunctionNode argument {index} {argument_cardinality}"
                f" differs from output {output_cardinality}"
            )
        any_optional = any(element_of(argument.output_type).optional for argument in self.arguments)
        assert element_of(self.output_type).optional == any_optional, (
            "FunctionNode output is not optional exactly where an argument is"
        )


@dataclass(eq=False)
class AggregateNode(AbstractLQPNode):
    """Reduces `operand` along its first axis past the aggregate's
    enclosing context `K`, once per row of `K`. The operand's cardinality
    starts with `K` and is longer; any axes past the folded one belong to
    its elements. `signature` is a call signature of its aggregate
    (`declared_by`), whose one parameter is the operand's type per row of
    `K`, after any implicit cast and with any optional list made present.
    The output's cardinality starts with `K` too, and its type per row of
    `K` is the signature's `result`, made optional when the folded list is,
    which may be a list (`single`), whose axes then follow `K`. The result's
    first lists (`first_lists`) leave the rows of the folded list they were
    in, so the node mints a fresh alignment for each, one per alignment they
    had; what is inside them keeps its alignments."""

    signature: AggregateCallSignature
    operand: LQPNode

    @property
    def context_depth(self) -> int:
        """The length of `K`: the output's and the operand's cardinalities
        agree up to there. Past it the operand has the folded axis, and the
        output the result's own axes, if any, whose first is fresh."""
        output_cardinality = cardinality_of(self.output_type)
        operand_cardinality = cardinality_of(self.operand.output_type)
        pairs = zip(output_cardinality, operand_cardinality, strict=False)
        for depth, (output_axis, operand_axis) in enumerate(pairs):
            if not same_axis(output_axis, operand_axis):
                return depth
        return min(len(output_cardinality), len(operand_cardinality))

    def __post_init__(self) -> None:
        # The signature is one of the aggregate's.
        aggregate = self.signature.declared_by
        assert any(signature is self.signature.declared for signature in aggregate.signatures), (
            f"AggregateNode signature is not one of {aggregate.name}'s"
        )

        operand_type = self.operand.output_type
        operand_cardinality = cardinality_of(operand_type)
        # The operand has a list past `K` to fold, which may be optional.
        depth = self.context_depth
        assert depth < len(operand_cardinality), (
            f"AggregateNode output {cardinality_of(self.output_type)} "
            f"leaves nothing of operand {operand_cardinality} to fold"
        )
        optional_list = is_optional_at(operand_type, depth)

        # The signature's parameter is the folded list, and its result is
        # the output per row of `K` apart from alignments. The call signature
        # checks that its types match its declared signature's patterns.
        folded = NqlType(strip(operand_type, depth).kind, optional=False)
        (parameter_type,) = self.signature.parameter_types
        assert same_type(parameter_type, folded, alignments=False), (
            f"AggregateNode signature is for {parameter_type}, but the folded list is {folded}"
        )
        result = self.signature.result
        output_per_row = strip(self.output_type, depth)
        # Of an optional list, the output is null where the list is.
        if optional_list:
            result = NqlType(result.kind, optional=True)
        assert same_type(output_per_row, result, alignments=False), (
            f"AggregateNode output {self.output_type} is not its signature's result: {result}"
        )

        # What is inside each first list of the result keeps its alignments.
        before = first_lists(result)
        after = first_lists(output_per_row)
        for old, new in zip(before, after, strict=True):
            assert same_type(
                strip(new, 1),
                strip(old, 1),
            ), "AggregateNode changes an alignment inside a first list"

        # Each first list has an alignment minted here, as picked.
        old_alignments = [cardinality_of(old)[0].alignment for old in before]
        new_alignments = [cardinality_of(new)[0].alignment for new in after]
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
class CastNode(AbstractLQPNode):
    """Casts `operand`'s value `depth` levels in to `target_type`. That
    value is, per row of the first `depth` axes, the list along axis
    `depth`, or past the last axis the element.
    The output keeps the operand's axes, and its `?`s above `depth`. From
    `depth` on, each level is optional as `target_type` says, so a cast
    may drop a `?` or add one. A null at a dropped `?` is a failure.
    With a `conversion`, which the type catalog declares from the
    operand's element type to the output's, each element is converted.
    Without one, the elements are kept.
    The value at `depth` is cast as a whole: on a failure, or an element
    that does not convert, the value becomes an error value. An error
    value that the cast reads, at or above the deepest level that it
    converts or whose `?` it drops, becomes the whole value instead; any
    other is kept unless the value fails.
    Under `cast_if`, the output is optional at `depth`, and a failure or
    an element that does not convert makes the value null. An error value
    that the cast reads is still the result.
    The builder makes a cast with a conversion for each implicit cast, and
    for an explicit one that changes the element. It makes one without a
    conversion for `x!`, including the `x!` it inserts for the frames of a
    projection step, and for an explicit cast that keeps the element."""

    operand: LQPNode
    conversion: Conversion | None
    cast_if: bool
    depth: int

    @property
    def target_type(self) -> NqlType:
        """The output's type at `depth`: what the cast gives the value there."""
        return strip(self.output_type, self.depth)

    @property
    def dropped_optional_levels(self) -> tuple[int, ...]:
        """The levels of the value at `depth`, counted in list levels from
        that value, whose `?` the cast drops."""
        operand_type = strip(self.operand.output_type, self.depth)
        element_level = len(cardinality_of(self.target_type))
        return tuple(
            level
            for level in range(element_level + 1)
            if is_optional_at(operand_type, level)
            if not is_optional_at(self.target_type, level)
        )

    def __post_init__(self) -> None:
        operand_type = self.operand.output_type
        operand_cardinality = cardinality_of(operand_type)

        # `depth` is a level of the operand.
        assert 0 <= self.depth <= len(operand_cardinality), (
            f"CastNode depth {self.depth} is past its operand's cardinality"
        )

        # The output keeps the operand's axes.
        assert same_cardinality(
            cardinality_of(self.output_type), operand_cardinality, optional=False
        ), (
            f"CastNode output {cardinality_of(self.output_type)} differs from operand "
            f"{operand_cardinality}"
        )

        # The output is optional where the operand is above `depth`; from
        # `depth` on it is optional as the target says.
        for level in range(self.depth):
            assert is_optional_at(self.output_type, level) == is_optional_at(operand_type, level), (
                f"CastNode output is not optional exactly where its operand is, at level {level}"
            )

        # `cast_if` gives null where the value does not cast.
        if self.cast_if:
            assert self.target_type.optional, "CastNode with cast_if is not optional at its depth"

        # The conversion takes the operand's element and gives the output's;
        # without one the element is kept.
        match self.conversion:
            case Conversion(source=source, target=target):
                assert element_kind(operand_type) == source, (
                    f"CastNode conversion from {source.name} does not take its operand"
                )
                assert element_kind(self.output_type) == target, (
                    f"CastNode conversion to {target.name} does not give its output"
                )
            case None:
                assert same_kind(element_kind(self.output_type), element_kind(operand_type)), (
                    "CastNode without a conversion changes its operand's element"
                )


@dataclass(eq=False)
class CoalesceNode(AbstractLQPNode):
    """`value ?? fallback`: per value resolved, `value` where it is present,
    otherwise `fallback`. The values resolved are those at the outermost
    optional level of `value` going inward from the enclosing context `K`:
    one per row of `K`, or, in a list that is not optional, the values at
    its first optional level.
    Both sides have the output's cardinality, of the same element type: the
    builder lifts the fallback, one value per row of `K`, to each value
    resolved, and casts a side whose element converts to the other's."""

    value: LQPNode
    fallback: LQPNode

    def __post_init__(self) -> None:
        value_type = self.value.output_type
        fallback_type = self.fallback.output_type
        cardinality = cardinality_of(self.output_type)
        assert element_of(value_type).optional, "CoalesceNode value is not optional"
        assert same_cardinality(cardinality_of(value_type), cardinality) and same_cardinality(
            cardinality_of(fallback_type), cardinality
        ), "CoalesceNode value, fallback and output differ in cardinality"
        assert element_of(self.output_type).optional == element_of(fallback_type).optional, (
            "CoalesceNode output element optional differs from its fallback's"
        )
        # The output element is each side's.
        element = element_kind(self.output_type)
        for side in (element_kind(value_type), element_kind(fallback_type)):
            assert same_kind(element, side), (
                "CoalesceNode output element differs from its value's and fallback's"
            )


@dataclass(eq=False)
class HasValueNode(AbstractLQPNode):
    """`has_value(operand)`: per value at the outermost optional level of
    `operand` going inward from the enclosing context `K`, whether it is
    present. That level is the output's cardinality; the operand is one
    value or one list per row of it."""

    operand: LQPNode

    def __post_init__(self) -> None:
        operand_type = self.operand.output_type
        depth = len(cardinality_of(self.output_type))
        assert is_optional_at(operand_type, depth), "HasValueNode operand is not optional"
        assert same_cardinality(
            cardinality_of(self.output_type), cardinality_of(operand_type)[:depth]
        ), "HasValueNode output is not at the operand's enclosing context"
        assert element_kind(self.output_type) == BOOL, "HasValueNode output is not bool"
        assert not element_of(self.output_type).optional, "HasValueNode output is optional"


type LQPNode = (
    LiteralNode
    | ListLiteralNode
    | StructNode
    | ProjectionNode
    | FieldAccessNode
    | LiftNode
    | FilterNode
    | GroupByNode
    | FlattenNode
    | FunctionNode
    | AggregateNode
    | ScanNode
    | CastNode
    | CoalesceNode
    | HasValueNode
)
