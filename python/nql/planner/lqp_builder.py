import functools
from typing import assert_never

from nql.exec.ops import AGGREGATE_OPS, BINARY_OPS, UNARY_OPS
from nql.planner import ast, lqp
from nql.planner.annotator import Annotator
from nql.planner.scope import (
    InputResolution,
    ItResolution,
    Resolution,
    SchemaResolution,
    SiblingResolution,
)
from nql.span import Span
from nql.types import Cardinality, NqlType, StructType, lift_cardinality


class Builder:
    """Builds an LQP from an annotated AST.

    Per docs/lqp.md, the LQP is a single-tier DAG:

    - Sibling references inside a struct/projection body lower to direct
      edges into the bound node's already-built LQP.
    - Name references that cross the input frame of a projection, value
      projection or filter lower to a FieldAccessNode wrapping that input's LQP.
    - The dot-access syntax (`.foo`) always lowers to a FieldAccessNode.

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
        # For each input of a projection, value projection, filter or
        # `group`, its LQP lifted to the enclosing row (`_build_input`).
        self._inputs: dict[int, lqp.LQPNode] = {}
        # For each struct literal or projection item expression, its LQP
        # lifted to the body's rows: what a sibling reference reads.
        self._bindings: dict[int, lqp.LQPNode] = {}

    def build(self, node: ast.Expression) -> lqp.LQPNode:
        return self._build(node, None)

    def source_span(self, node: lqp.LQPNode) -> Span | None:
        """The query text an LQP node came from, if this builder built it."""
        return self._spans.get(id(node))

    def _build(self, node: ast.Expression, parent_lqp: lqp.LQPNode | None) -> lqp.LQPNode:
        assert id(node) not in self._built, "AST node lowered twice"
        result = self._build_node(node, parent_lqp)
        self._built[id(node)] = result
        # First wins: a node shared by a wrapper (`x.(e)` returns e's LQP)
        # keeps the inner span, and a sibling ref keeps its definition's.
        # A filter or projection is its own `[...]` / `.{...}`, not its input.
        match node:
            case ast.Filter(suffix_span=span) | ast.Projection(suffix_span=span):
                pass
            case _:
                span = node.span
        self._spans.setdefault(id(result), span)
        return result

    def _input_lqp(self, node: ast.Expression) -> lqp.LQPNode:
        # A frame's input: lifted to the enclosing row for an input frame,
        # the value as built for a pipe's.
        if id(node) in self._inputs:
            return self._inputs[id(node)]
        return self._built_lqp(node)

    def _build_input(self, node: ast.Expression, parent_lqp: lqp.LQPNode | None) -> lqp.LQPNode:
        """Builds the input of a projection, value projection, filter or
        `group`, lifted to the enclosing row as the annotator lifted it.
        `parent_lqp` is the innermost enclosing input, whose cardinality is
        that row's."""
        input_lqp = self._build(node, parent_lqp)
        if parent_lqp is not None:
            # The lift stands for the input expression, lifted to the row.
            input_lqp = self._lift_to(
                input_lqp, parent_lqp.output_type.cardinality, parent_lqp, node.span
            )
        fitted_type = self._annotator.input_types[id(node)]
        assert input_lqp.output_type.cardinality == fitted_type.cardinality
        self._inputs[id(node)] = input_lqp
        return input_lqp

    def _built_lqp(self, node: ast.Expression) -> lqp.LQPNode:
        # Scope only exposes entries whose producer is lexically earlier
        # (docs/scope.md), so the target is always built already.
        return self._built[id(node)]

    def _build_node(self, node: ast.Expression, parent_lqp: lqp.LQPNode | None) -> lqp.LQPNode:
        match node:
            case ast.Literal():
                return lqp.LiteralNode(output_type=self._type_of(node), value=node.value)
            case ast.StructLiteral():
                output_type = self._type_of(node)
                fields: list[tuple[str, lqp.LQPNode]] = []
                for field in node.fields:
                    # The annotator rejects `*` in a struct literal.
                    assert isinstance(field, ast.StructItem)
                    field_lqp = self._build(field.expr, parent_lqp)
                    if output_type.cardinality:
                        assert parent_lqp is not None
                        assert parent_lqp.output_type.cardinality == output_type.cardinality
                        field_lqp = self._lift_to(
                            field_lqp, output_type.cardinality, parent_lqp, field.expr.span
                        )
                    self._assert_fitted(field_lqp, output_type.cardinality)
                    self._bindings[id(field.expr)] = field_lqp
                    fields.append((field.name, field_lqp))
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
                left = self._lift_to(left, output_type.cardinality, right, node.left.span)
                right = self._lift_to(right, output_type.cardinality, left, node.right.span)
                self._assert_fitted(left, output_type.cardinality)
                self._assert_fitted(right, output_type.cardinality)
                return lqp.BinaryExprNode(
                    output_type=output_type,
                    op=BINARY_OPS[node.op],
                    left=left,
                    right=right,
                )
            case ast.UnaryExpr():
                return lqp.UnaryExprNode(
                    output_type=self._type_of(node),
                    op=UNARY_OPS[node.op],
                    operand=self._build(node.operand, parent_lqp),
                )
            case ast.Filter():
                return self._build_filter(node, parent_lqp)
            case ast.Call(name="group"):
                return self._build_group(node, parent_lqp)
            case ast.Call():
                return lqp.AggregateNode(
                    output_type=self._type_of(node),
                    op=AGGREGATE_OPS[node.name],
                    operand=self._build(node.args[0], parent_lqp),
                )
            case ast.NameRef():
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
            case SiblingResolution(producer=producer):
                return self._bindings[id(producer)]
            case ItResolution(input_expr=input_expr):
                return self._input_lqp(input_expr)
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
            producer=self._input_lqp(resolution.input_expr),
            field_name=resolution.field_name,
        )

    def _type_of(self, node: ast.Node) -> NqlType:
        return self._annotator.type_of(node)

    def _lift_to(
        self, producer: lqp.LQPNode, target: Cardinality, donor: lqp.LQPNode, span: Span
    ) -> lqp.LQPNode:
        """`producer` fitted to `target`, lifted over `donor` if needed; a new
        lift's source is `span`, the expression being fitted."""
        lifted_type = lift_cardinality(producer.output_type, target)
        if lifted_type.cardinality == producer.output_type.cardinality:
            return producer
        assert donor.output_type.cardinality == target, (
            f"lift donor cardinality {donor.output_type.cardinality} does not match target {target}"
        )
        residual = tuple(
            alignment
            for alignment in producer.output_type.cardinality
            if alignment not in donor.output_type.cardinality
        )
        assert lifted_type.cardinality == donor.output_type.cardinality + residual, (
            f"LiftNode output {lifted_type.cardinality} inconsistent with "
            f"producer {producer.output_type.cardinality} and donor {donor.output_type.cardinality}"
        )
        lift = lqp.LiftNode(output_type=lifted_type, producer=producer, donor=donor)
        self._spans[id(lift)] = span
        return lift

    @staticmethod
    def _assert_fitted(child: lqp.LQPNode, target: Cardinality) -> None:
        # Local LQP invariant: every child of a multi-input node arrives at
        # the cardinality `lift_cardinality` would produce when fitting
        # the child under `target`. Catches any code path that bypasses
        # `_lift_to` before the bad LQP propagates to execution.
        assert (
            lift_cardinality(child.output_type, target).cardinality == child.output_type.cardinality
        ), (
            f"unfitted child: cardinality {child.output_type.cardinality} "
            f"not aligned to parent {target}"
        )

    def _build_projection(
        self, node: ast.Projection, parent_lqp: lqp.LQPNode | None
    ) -> lqp.ProjectionNode:
        # Build the input first so subsequent _field_access calls can
        # reuse the cached input LQP, and so the projection can carry
        # an input edge as a uniform shape source for table cases.
        input_lqp = self._build_input(node.obj, parent_lqp)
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
                    item_lqp = self._build(expr, input_lqp)
                    item_lqp = self._lift_to(
                        item_lqp, output_type.cardinality, input_lqp, expr.span
                    )
                    self._assert_fitted(item_lqp, output_type.cardinality)
                    self._bindings[id(expr)] = item_lqp
                    items.append((name, item_lqp))
        return lqp.ProjectionNode(
            output_type=output_type,
            fields=tuple(items),
            input=input_lqp if output_type.cardinality else None,
        )

    def _build_value_projection(
        self, node: ast.ValueProjection, parent_lqp: lqp.LQPNode | None
    ) -> lqp.LQPNode:
        # Built like one projection item over the input, without a node to
        # assemble a struct: the fitted value is its LQP.
        input_lqp = self._build_input(node.obj, parent_lqp)
        value_lqp = self._build(node.expr, input_lqp)
        # A lift here is the whole `x.(e)`: e's value fitted to x's elements.
        value_lqp = self._lift_to(
            value_lqp, input_lqp.output_type.cardinality, input_lqp, node.span
        )
        self._assert_fitted(value_lqp, input_lqp.output_type.cardinality)
        return value_lqp

    def _build_filter(self, node: ast.Filter, parent_lqp: lqp.LQPNode | None) -> lqp.FilterNode:
        input_lqp = self._build_input(node.obj, parent_lqp)
        predicate_lqp = self._build(node.predicate, input_lqp)
        predicate_lqp = self._lift_to(
            predicate_lqp, input_lqp.output_type.cardinality, input_lqp, node.predicate.span
        )
        self._assert_fitted(predicate_lqp, input_lqp.output_type.cardinality)
        return lqp.FilterNode(
            output_type=self._type_of(node),
            input=input_lqp,
            predicate=predicate_lqp,
        )

    def _build_group(self, node: ast.Call, parent_lqp: lqp.LQPNode | None) -> lqp.GroupByNode:
        # The `by:` body is built like a projection body over the input,
        # giving one key struct per element.
        input_lqp = self._build_input(node.args[0], parent_lqp)
        by = self._annotator.group_body_of(node)
        key_lqp = self._build_projection_body(by.fields, input_lqp, self._type_of(by))
        self._spans.setdefault(id(key_lqp), by.span)
        output_type = self._type_of(node)
        # The executor keeps in `value` rows the fields `value`'s type lists.
        assert isinstance(input_lqp.output_type, StructType)
        assert isinstance(output_type, StructType)
        value_type = output_type.get_field("value").field_type
        assert isinstance(value_type, StructType)
        assert {f.name for f in value_type.fields} <= {f.name for f in input_lqp.output_type.fields}
        return lqp.GroupByNode(
            output_type=output_type,
            input=input_lqp,
            key=key_lqp,
        )
