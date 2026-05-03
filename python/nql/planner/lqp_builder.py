import functools
from typing import assert_never

from nql.exec.ops import BINARY_OPS, UNARY_OPS
from nql.planner import ast, lqp
from nql.planner.annotator import Annotator
from nql.planner.scope import InputResolution, Resolution, SchemaResolution, SiblingResolution
from nql.types import NqlType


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

    `build` and `_field_access` are memoized by argument identity so a
    shared sub-expression (sibling ref to a built node, or repeated
    access to the same input field within a projection) lowers to one
    LQP node — the shared edges in docs/lqp.md's Design A diagram."""

    def __init__(self, annotator: Annotator) -> None:
        self._annotator = annotator

    @functools.cache  # noqa: B019  -- Builder is query-scoped; leak is bounded.
    def build(self, node: ast.Expression) -> lqp.LQPNode:
        match node:
            case ast.Literal():
                return lqp.LiteralNode(output_type=self._type_of(node), value=node.value)
            case ast.StructLiteral():
                return lqp.ProjectionNode(
                    output_type=self._type_of(node),
                    fields=tuple((field.name, self.build(field.value)) for field in node.fields),
                    input=None,
                )
            case ast.FieldAccess():
                return lqp.FieldAccessNode(
                    output_type=self._type_of(node),
                    producer=self.build(node.obj),
                    field_name=node.name,
                )
            case ast.BinaryExpr():
                return lqp.BinaryExprNode(
                    output_type=self._type_of(node),
                    op=BINARY_OPS[node.op],
                    left=self.build(node.left),
                    right=self.build(node.right),
                )
            case ast.UnaryExpr():
                return lqp.UnaryExprNode(
                    output_type=self._type_of(node),
                    op=UNARY_OPS[node.op],
                    operand=self.build(node.operand),
                )
            case ast.NameRef():
                return self._lower_resolution(self._annotator.resolution_of(node))
            case ast.Projection():
                return self._build_projection(node)
            case _:
                assert_never(node)

    def _lower_resolution(self, resolution: Resolution) -> lqp.LQPNode:
        match resolution:
            case SiblingResolution(producer=producer):
                return self.build(producer)
            case InputResolution():
                return self._field_access(resolution)
            case SchemaResolution(key=key, nql_type=nql_type):
                return lqp.ScanNode(output_type=nql_type, key=key)

    @functools.cache  # noqa: B019  -- Builder is query-scoped; leak is bounded.
    def _field_access(self, resolution: InputResolution) -> lqp.FieldAccessNode:
        # Two InputResolutions for the same logical access compare equal
        # (field_type is compare=False), so this cache produces one
        # FieldAccessNode per (input_expr, field_name).
        return lqp.FieldAccessNode(
            output_type=resolution.field_type,
            producer=self.build(resolution.input_expr),
            field_name=resolution.field_name,
        )

    def _type_of(self, node: ast.Node) -> NqlType:
        return self._annotator.type_of(node)

    def _build_projection(self, node: ast.Projection) -> lqp.ProjectionNode:
        # Build the input first so subsequent _field_access calls can
        # reuse the cached input LQP, and so the projection can carry
        # an input edge as a uniform shape source for table cases.
        input_lqp = self.build(node.obj)
        items: list[tuple[str, lqp.LQPNode]] = []
        for item in node.items:
            match item:
                case ast.Star():
                    for resolution in self._annotator.star_expansion_of(item):
                        items.append((resolution.field_name, self._field_access(resolution)))
                case ast.BareField(name=name):
                    items.append(
                        (name, self._lower_resolution(self._annotator.resolution_of(item)))
                    )
                case ast.ComputedField(name=name, expr=expr):
                    items.append((name, self.build(expr)))
        output_type = self._type_of(node)
        return lqp.ProjectionNode(
            output_type=output_type,
            fields=tuple(items),
            input=input_lqp if output_type.cardinality else None,
        )
