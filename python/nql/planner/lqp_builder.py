import functools
from typing import assert_never

from nql.functions.declarations import AggregateFunction, GroupFunction
from nql.planner import ast, lqp
from nql.planner.annotator import Annotator
from nql.planner.scope import (
    BoundResolution,
    InputResolution,
    Resolution,
    SchemaResolution,
    SiblingResolution,
)
from nql.span import Span
from nql.types import BoolType, IntType, NqlType, struct_element


class Builder:
    """Builds an LQP from an annotated AST.

    Per docs/lqp.md, the LQP is a single-tier DAG:

    - Sibling references inside a struct/projection body lower to direct
      edges into the bound node's already-built LQP.
    - Name references that cross the input frame of a projection, value
      projection or filter lower to a FieldAccessNode wrapping that input's LQP.
    - The dot-access syntax (`.foo`) always lowers to a FieldAccessNode.
    - A name reference or literal the annotator lifted to its context is
      wrapped in a LiftNode over the innermost input, with the zip depth the
      annotator recorded; a binary operator lifts an operand that is one
      value per row to the other operand. No other node lifts.

    Each AST node is built once; a reference, possibly through an
    enclosing frame, reuses the built LQP of what its resolution names
    (docs/lqp.md).

    No optimization passes run here; this is the literal AST-built form
    described in the design doc. Static-shortcut and CSE passes belong
    in later passes (none implemented yet).

    `_built` and the memoized `_field_access` make a shared
    sub-expression (sibling ref to a built node, or repeated access to
    the same input field) lower to one LQP node — the shared edges in
    docs/lqp.md's Design A diagram.

    A Builder lowers one AST once: calling `build` twice with the same
    node asserts, so construct a fresh Builder per query."""

    def __init__(self, annotator: Annotator) -> None:
        self._annotator = annotator
        # LQP for every AST node built so far, keyed by `id(node)`.
        self._built: dict[int, lqp.LQPNode] = {}
        # Source span for each LQP node, keyed by `id(lqp_node)`: the first
        # AST node that produced it, or for nodes the builder adds itself
        # (lifts, group keys, `*` reads) the source they stand for.
        self._spans: dict[int, Span] = {}

    def build(self, node: ast.Expression) -> lqp.LQPNode:
        return self._build(node, None)

    def source_span(self, node: lqp.LQPNode) -> Span | None:
        """The query text an LQP node came from, if this builder built it."""
        return self._spans.get(id(node))

    def _build(self, node: ast.Expression, parent_lqp: lqp.LQPNode | None) -> lqp.LQPNode:
        assert id(node) not in self._built, "AST node lowered twice"
        result = self._build_node(node, parent_lqp)
        # First wins: a node shared by a wrapper (`x.(e)` returns e's LQP)
        # keeps the inner span, and a sibling ref keeps its definition's.
        # A bracket or projection is its own `[...]` / `.{...}`, not its input.
        match node:
            case ast.Bracket(suffix_span=span) | ast.Projection(suffix_span=span):
                pass
            case _:
                span = node.span
        self._spans.setdefault(id(result), span)
        result = self._lift_to_context(result, node, parent_lqp, span)
        # Nodes built outside `_build` (a group's key projection, `*` field
        # accesses, an operand's lift) are not covered by this check.
        annotated_type = self._type_of(node)
        assert result.output_type == annotated_type, (
            f"LQP output type {result.output_type} differs from annotated {annotated_type}"
        )
        self._built[id(node)] = result
        return result

    def _lift_to_context(
        self,
        result: lqp.LQPNode,
        node: ast.Expression,
        parent_lqp: lqp.LQPNode | None,
        span: Span,
    ) -> lqp.LQPNode:
        """`result`, built for a name or literal, zipped with the first
        `zip_depth` axes of its context and broadcast over the rest, when the
        annotator recorded a zip depth for `node` (`_lift_to_context` there);
        otherwise `result` unchanged. `parent_lqp` is the innermost input,
        whose cardinality is the context."""
        zip_depth = self._annotator.zip_depth_of(node)
        if zip_depth is None:
            return result
        assert parent_lqp is not None
        return self._lift(result, parent_lqp, zip_depth, span)

    def _built_lqp(self, node: ast.Expression) -> lqp.LQPNode:
        # Scope only exposes entries whose producer is lexically earlier
        # (docs/scope.md), so the target is always built already.
        return self._built[id(node)]

    def _build_node(self, node: ast.Expression, parent_lqp: lqp.LQPNode | None) -> lqp.LQPNode:
        match node:
            case ast.Literal():
                # The literal itself; `_build` lifts it to its context.
                return lqp.LiteralNode(
                    output_type=NqlType(self._type_of(node).element), value=node.value
                )
            case ast.StructLiteral():
                # One struct per row of the context; every field already
                # starts with it.
                output_type = self._type_of(node)
                fields: list[tuple[str, lqp.LQPNode]] = []
                for field in node.fields:
                    # The annotator rejects `*` in a struct literal.
                    assert isinstance(field, ast.StructItem)
                    fields.append((field.name, self._build(field.expr, parent_lqp)))
                return lqp.ProjectionNode(
                    output_type=output_type,
                    fields=tuple(fields),
                    input=parent_lqp if output_type.cardinality else None,
                )
            case ast.FieldAccess():
                return lqp.FieldAccessNode(
                    output_type=self._type_of(node),
                    producer=self._build(node.obj, parent_lqp),
                    field_name=node.name,
                )
            case ast.BinaryExpr():
                left = self._build(node.left, parent_lqp)
                right = self._build(node.right, parent_lqp)
                output_type = self._type_of(node)
                # The shorter operand is one value per row of the context
                # (the annotator checked it): pair it with those rows.
                left = self._lift_operand(left, right, node.left.span)
                right = self._lift_operand(right, left, node.right.span)
                return lqp.BinaryExprNode(
                    output_type=output_type,
                    op=self._annotator.binary_operator_of(node),
                    left=left,
                    right=right,
                )
            case ast.UnaryExpr():
                return lqp.UnaryExprNode(
                    output_type=self._type_of(node),
                    op=self._annotator.unary_operator_of(node),
                    operand=self._build(node.operand, parent_lqp),
                )
            case ast.Bracket():
                return self._build_bracket(node, parent_lqp)
            case ast.Call():
                call = self._annotator.call_resolution_of(node)
                match call.function:
                    case AggregateFunction():
                        return lqp.AggregateNode(
                            output_type=self._type_of(node),
                            function=call.function,
                            operand=self._build(call.arguments["operand"], parent_lqp),
                        )
                    case GroupFunction():
                        return self._build_group(node, call.arguments, parent_lqp)
                    case _:
                        raise AssertionError(f"no LQP for function {call.function.name!r}")
            case ast.NameRef():
                # The value where it is stored; `_build` lifts it to its context.
                return self._lower_resolution(self._annotator.resolution_of(node))
            case ast.Projection():
                return self._build_projection(node, parent_lqp)
            case ast.Pipe():
                # No node of its own: `it` in the body is a direct edge to the
                # input's built LQP.
                self._build(node.input, parent_lqp)
                return self._build(node.body, parent_lqp)
            case ast.ValueProjection():
                return self._build_value_projection(node, parent_lqp)
            case _:
                assert_never(node)

    def _lower_resolution(self, resolution: Resolution) -> lqp.LQPNode:
        match resolution:
            case SiblingResolution(producer=producer) | BoundResolution(input_expr=producer):
                return self._built_lqp(producer)
            case InputResolution():
                return self._field_access(resolution)
            case SchemaResolution(key=key, nql_type=nql_type):
                return lqp.ScanNode(output_type=nql_type, key=key)

    @functools.cache  # noqa: B019  -- Builder is query-scoped; leak is bounded.
    def _field_access(self, resolution: InputResolution) -> lqp.FieldAccessNode:
        # Two InputResolutions for the same logical access compare equal
        # (field_type is compare=False), so each (input_expr, field_name)
        # pair lowers to one FieldAccessNode over the input's built LQP.
        return lqp.FieldAccessNode(
            output_type=resolution.field_type,
            producer=self._built_lqp(resolution.input_expr),
            field_name=resolution.field_name,
        )

    def _type_of(self, node: ast.Node) -> NqlType:
        return self._annotator.type_of(node)

    def _lift_operand(self, operand: lqp.LQPNode, other: lqp.LQPNode, span: Span) -> lqp.LQPNode:
        """`operand` lifted to `other` when it is shorter: it is one value per
        row of the context, so it is zipped with all its axes."""
        operand_depth = len(operand.output_type.cardinality)
        if operand_depth >= len(other.output_type.cardinality):
            return operand
        return self._lift(operand, other, operand_depth, span)

    def _lift(
        self, producer: lqp.LQPNode, donor: lqp.LQPNode, zip_depth: int, span: Span
    ) -> lqp.LiftNode:
        """`producer` zipped with the first `zip_depth` axes of `donor` and
        broadcast over the rest; its source is `span`."""
        producer_type = producer.output_type
        output_cardinality = donor.output_type.cardinality + producer_type.cardinality[zip_depth:]
        lift = lqp.LiftNode(
            output_type=NqlType(producer_type.element, output_cardinality),
            producer=producer,
            donor=donor,
            zip_depth=zip_depth,
        )
        self._spans[id(lift)] = span
        return lift

    def _build_projection(
        self, node: ast.Projection, parent_lqp: lqp.LQPNode | None
    ) -> lqp.ProjectionNode:
        # Build the input first so subsequent _field_access calls can
        # reuse the cached input LQP, and so the projection can carry
        # an input edge as a uniform shape source for table cases.
        input_lqp = self._build(node.obj, parent_lqp)
        return self._build_projection_body(node.items, input_lqp, self._type_of(node))

    def _build_projection_body(
        self, body: list[ast.BodyItem], input_lqp: lqp.LQPNode, output_type: NqlType
    ) -> lqp.ProjectionNode:
        """The body of a projection over the built `input_lqp`, per element;
        also a `group`'s `by:` key."""
        items: list[tuple[str, lqp.LQPNode]] = []
        for item in body:
            match item:
                case ast.Star():
                    for resolution in self._annotator.star_expansion_of(item):
                        access = self._field_access(resolution)
                        self._spans.setdefault(id(access), item.span)
                        items.append((resolution.field_name, access))
                case ast.StructItem(name=name, expr=expr):
                    items.append((name, self._build(expr, input_lqp)))
        return lqp.ProjectionNode(
            output_type=output_type,
            fields=tuple(items),
            input=input_lqp if output_type.cardinality else None,
        )

    def _build_value_projection(
        self, node: ast.ValueProjection, parent_lqp: lqp.LQPNode | None
    ) -> lqp.LQPNode:
        # Built like one projection item over the input, without a node to
        # assemble a struct: the value per element is its LQP.
        input_lqp = self._build(node.obj, parent_lqp)
        return self._build(node.expr, input_lqp)

    def _build_bracket(
        self, node: ast.Bracket, parent_lqp: lqp.LQPNode | None
    ) -> lqp.FilterNode | lqp.IndexNode:
        # The expression is built per element of the input, like a projection
        # item; its type says whether it is a predicate or an index.
        input_lqp = self._build(node.obj, parent_lqp)
        expr_lqp = self._build(node.expr, input_lqp)
        match expr_lqp.output_type.element:
            case BoolType():
                return lqp.FilterNode(
                    output_type=self._type_of(node),
                    input=input_lqp,
                    predicate=expr_lqp,
                )
            case IntType():
                return lqp.IndexNode(
                    output_type=self._type_of(node),
                    input=input_lqp,
                    index=expr_lqp,
                )
            case _:
                raise AssertionError("the annotator accepts only a bool or an int in a bracket")

    def _build_group(
        self,
        node: ast.Call,
        arguments: dict[str, ast.Expression],
        parent_lqp: lqp.LQPNode | None,
    ) -> lqp.GroupByNode:
        # The `by:` body is built like a projection body over the input,
        # giving one key struct per element.
        input_lqp = self._build(arguments["input"], parent_lqp)
        by = arguments["by"]
        # The annotator rejects a `by:` that is not a struct literal.
        assert isinstance(by, ast.StructLiteral)
        key_lqp = self._build_projection_body(by.fields, input_lqp, self._type_of(by))
        self._spans.setdefault(id(key_lqp), by.span)
        output_type = self._type_of(node)
        # The executor keeps in `value` rows the fields `value`'s type lists.
        input_struct = struct_element(input_lqp.output_type)
        output_struct = struct_element(output_type)
        value_type = output_struct.get_field("value").field_type
        value_struct = struct_element(value_type)
        assert {f.name for f in value_struct.fields} <= {f.name for f in input_struct.fields}
        return lqp.GroupByNode(
            output_type=output_type,
            input=input_lqp,
            key=key_lqp,
        )
