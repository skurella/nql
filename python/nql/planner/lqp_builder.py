from typing import assert_never

from nql.planner import ast, lqp


def build(node: ast.Expression) -> lqp.LQPNode:
    """Build an LQP from a fully-annotated AST. Assumes annotation succeeded."""
    match node:
        case ast.Literal():
            return _build_literal(node)
        case ast.StructLiteral():
            return _build_struct_literal(node)
        case ast.FieldAccess():
            return _build_field_access(node)
        case _:
            assert_never(node)


def _build_literal(node: ast.Literal) -> lqp.LiteralNode:
    assert node.output_type is not None, "annotate() must run before build()"
    return lqp.LiteralNode(output_type=node.output_type, value=node.value)


def _build_field_access(node: ast.FieldAccess) -> lqp.FieldAccessNode:
    assert node.output_type is not None, "annotate() must run before build()"
    return lqp.FieldAccessNode(output_type=node.output_type, obj=build(node.obj), field=node.name)


def _build_struct_literal(node: ast.StructLiteral) -> lqp.StructNode:
    assert node.output_type is not None, "annotate() must run before build()"
    fields = tuple((f.name, build(f.value)) for f in node.fields)
    return lqp.StructNode(output_type=node.output_type, fields=fields)
