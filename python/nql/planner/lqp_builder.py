import functools
from typing import assert_never

from nql.exec.ops import AGGREGATE_OPS, BINARY_OPS, UNARY_OPS
from nql.planner import ast, lqp
from nql.planner.annotator import Annotator
from nql.planner.scope import InputResolution, Resolution, SchemaResolution, SiblingResolution
from nql.type_syntax import TypeValue
from nql.types import Cardinality, NqlType, lift_cardinality


class Builder:
    """Builds an LQP from an annotated AST.

    Per docs/lqp.md, the LQP is a single-tier DAG:

    - Sibling references inside a struct/projection body lower to direct
      edges into the bound node's already-built LQP.
    - Name references that cross a projection's input frame lower to a
      FieldAccessNode wrapping the input's LQP.
    - The dot-access syntax (`.foo`) always lowers to a FieldAccessNode.

    No optimization passes run here; this is the literal AST-built form
    described in the design doc. Static-shortcut and CSE passes belong
    in later passes (none implemented yet).

    `_build` and `_field_access` are memoized by argument identity so a
    shared sub-expression (sibling ref to a built node, or repeated
    access to the same input field within a projection) lowers to one
    LQP node — the shared edges in docs/lqp.md's Design A diagram."""

    def __init__(self, annotator: Annotator) -> None:
        self._annotator = annotator

    def build(self, node: ast.Expression) -> lqp.LQPNode:
        return self._build(node, None)

    @functools.cache  # noqa: B019  -- Builder is query-scoped; leak is bounded.
    def _build(self, node: ast.Expression, parent_lqp: lqp.LQPNode | None) -> lqp.LQPNode:
        match node:
            case ast.Literal():
                return lqp.LiteralNode(output_type=self._type_of(node), value=node.value)
            case ast.StructLiteral():
                output_type = self._type_of(node)
                fields: list[tuple[str, lqp.LQPNode]] = []
                for field in node.fields:
                    field_lqp = self._build(field.expr, parent_lqp)
                    if output_type.cardinality:
                        assert parent_lqp is not None
                        assert parent_lqp.output_type.cardinality == output_type.cardinality
                        field_lqp = self._lift_to(field_lqp, output_type.cardinality, parent_lqp)
                    self._assert_fitted(field_lqp, output_type.cardinality)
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
                left = self._lift_to(left, output_type.cardinality, right)
                right = self._lift_to(right, output_type.cardinality, left)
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
            case ast.GroupBy():
                return self._build_group_by(node, parent_lqp)
            case ast.Aggregate():
                return lqp.AggregateNode(
                    output_type=self._type_of(node),
                    op=AGGREGATE_OPS[node.op],
                    operand=self._build(node.operand, parent_lqp),
                )
            case ast.NameRef():
                type_value = self._annotator.type_literal_of(node)
                if type_value is not None:
                    # A bare scalar type name used as a value (`int`).
                    return self._type_literal_node(node, type_value)
                return self._lower_resolution(self._annotator.resolution_of(node), parent_lqp)
            case ast.Projection():
                return self._build_projection(node, parent_lqp)
            case ast.StructTypeExpr() | ast.ArrayTypeExpr():
                type_value = self._annotator.type_literal_of(node)
                assert type_value is not None
                return self._type_literal_node(node, type_value)
            case _:
                assert_never(node)

    def _lower_resolution(
        self, resolution: Resolution, parent_lqp: lqp.LQPNode | None
    ) -> lqp.LQPNode:
        match resolution:
            case SiblingResolution(producer=producer):
                return self._build(producer, parent_lqp)
            case InputResolution():
                assert parent_lqp is not None
                return self._field_access(resolution, parent_lqp)
            case SchemaResolution(key=key, nql_type=nql_type):
                return lqp.ScanNode(output_type=nql_type, key=key)

    @functools.cache  # noqa: B019  -- Builder is query-scoped; leak is bounded.
    def _field_access(
        self, resolution: InputResolution, producer: lqp.LQPNode
    ) -> lqp.FieldAccessNode:
        # Two InputResolutions for the same logical access compare equal
        # (field_type is compare=False). Pairing the resolution with the
        # already-built input LQP produces one FieldAccessNode per
        # (input_expr, field_name, input_lqp) context.
        return lqp.FieldAccessNode(
            output_type=resolution.field_type,
            producer=producer,
            field_name=resolution.field_name,
        )

    def _type_of(self, node: ast.Node) -> NqlType:
        return self._annotator.type_of(node)

    def _type_literal_node(self, node: ast.Node, type_value: TypeValue) -> lqp.LiteralNode:
        # A type used as a value lowers to an ordinary constant carrying the
        # structured TypeValue; its TypeType output_type marks it as a type.
        return lqp.LiteralNode(output_type=self._type_of(node), value=type_value)

    def _lift_to(
        self, producer: lqp.LQPNode, target: Cardinality, donor: lqp.LQPNode
    ) -> lqp.LQPNode:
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
        return lqp.LiftNode(output_type=lifted_type, producer=producer, donor=donor)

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
        input_lqp = self._build(node.obj, parent_lqp)
        items: list[tuple[str, lqp.LQPNode]] = []
        output_type = self._type_of(node)
        for item in node.items:
            match item:
                case ast.Star():
                    for resolution in self._annotator.star_expansion_of(item):
                        items.append(
                            (resolution.field_name, self._field_access(resolution, input_lqp))
                        )
                case ast.BareField(name=name):
                    resolution = self._annotator.resolution_of(item)
                    item_lqp = self._lower_resolution(resolution, input_lqp)
                    items.append((name, item_lqp))
                case ast.ComputedField(name=name, expr=expr):
                    item_lqp = self._build(expr, input_lqp)
                    item_lqp = self._lift_to(item_lqp, output_type.cardinality, input_lqp)
                    self._assert_fitted(item_lqp, output_type.cardinality)
                    items.append((name, item_lqp))
        return lqp.ProjectionNode(
            output_type=output_type,
            fields=tuple(items),
            input=input_lqp if output_type.cardinality else None,
        )

    def _build_filter(self, node: ast.Filter, parent_lqp: lqp.LQPNode | None) -> lqp.FilterNode:
        input_lqp = self._build(node.obj, parent_lqp)
        predicate_lqp = self._build(node.predicate, input_lqp)
        predicate_lqp = self._lift_to(predicate_lqp, input_lqp.output_type.cardinality, input_lqp)
        self._assert_fitted(predicate_lqp, input_lqp.output_type.cardinality)
        return lqp.FilterNode(
            output_type=self._type_of(node),
            input=input_lqp,
            predicate=predicate_lqp,
        )

    def _build_group_by(self, node: ast.GroupBy, parent_lqp: lqp.LQPNode | None) -> lqp.GroupByNode:
        input_lqp = self._build(node.obj, parent_lqp)
        return lqp.GroupByNode(
            output_type=self._type_of(node),
            input=input_lqp,
            keys=self._annotator.group_by_keys_of(node),
        )
