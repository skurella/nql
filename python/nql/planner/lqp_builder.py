from typing import assert_never

from nql.planner import ast, lqp


def build(node: ast.Expression) -> lqp.LQPNode:
    """Build an LQP from a fully-annotated AST. Assumes annotation succeeded."""
    match node:
        case ast.Literal():
            return _build_literal(node)
        case _:
            assert_never(node)


def _build_literal(node: ast.Literal) -> lqp.LiteralNode:
    assert node.output_type is not None, "annotate() must run before build()"
    return lqp.LiteralNode(output_type=node.output_type, value=node.value)
