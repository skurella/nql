from __future__ import annotations

from typing import assert_never

from nql.planner import ast


def format_ast(root: ast.Expression) -> str:
    """Serialize an AST to an indented tree. Each node shows its kind, any
    name/value/op it carries, and its source span. Children are indented."""
    lines: list[str] = []

    def span(node: ast.Node) -> str:
        return f"@{node.span.start}:{node.span.end}"

    def walk(
        node: ast.Expression | ast.StructItem | ast.ProjectionItem | ast.GroupByKey,
        indent: int,
    ) -> None:
        prefix = " " * indent
        match node:
            case ast.Literal(value=value):
                lines.append(f"{prefix}literal {repr(value)} {span(node)}")
            case ast.StructItem(name=name, expr=expr):
                lines.append(f'{prefix}struct_item "{name}" {span(node)}')
                walk(expr, indent + 2)
            case ast.StructLiteral(fields=fields):
                lines.append(f"{prefix}struct {span(node)}")
                for field in fields:
                    walk(field, indent + 2)
            case ast.FieldAccess(obj=obj, name=name):
                lines.append(f'{prefix}field_access "{name}" {span(node)}')
                walk(obj, indent + 2)
            case ast.BinaryExpr(op=operator, left=left, right=right):
                lines.append(f"{prefix}binary_expr {operator} {span(node)}")
                walk(left, indent + 2)
                walk(right, indent + 2)
            case ast.UnaryExpr(op=operator, operand=operand):
                lines.append(f"{prefix}unary_expr {operator} {span(node)}")
                walk(operand, indent + 2)
            case ast.Filter(obj=obj, predicate=predicate):
                lines.append(f"{prefix}filter {span(node)}")
                lines.append(f"{prefix}  obj:")
                walk(obj, indent + 4)
                lines.append(f"{prefix}  predicate:")
                walk(predicate, indent + 4)
            case ast.GroupBy(obj=obj, keys=keys):
                lines.append(f"{prefix}group_by {span(node)}")
                walk(obj, indent + 2)
                for key in keys:
                    walk(key, indent + 2)
            case ast.Aggregate(op=op, operand=operand):
                lines.append(f"{prefix}aggregate {op} {span(node)}")
                walk(operand, indent + 2)
            case ast.NameRef(name=name):
                lines.append(f'{prefix}name_ref "{name}" {span(node)}')
            case ast.BareField(name=name):
                lines.append(f'{prefix}bare_field "{name}" {span(node)}')
            case ast.ComputedField(name=name, expr=expr):
                lines.append(f'{prefix}computed_field "{name}" {span(node)}')
                walk(expr, indent + 2)
            case ast.Star():
                lines.append(f"{prefix}star {span(node)}")
            case ast.Projection(obj=obj, items=items):
                lines.append(f"{prefix}projection {span(node)}")
                walk(obj, indent + 2)
                for item in items:
                    walk(item, indent + 2)
            case ast.StructTypeExpr(fields=fields):
                lines.append(f"{prefix}struct_type {span(node)}")
                for field in fields:
                    walk(field, indent + 2)
            case ast.ArrayTypeExpr(inner=inner):
                lines.append(f"{prefix}array_type {span(node)}")
                walk(inner, indent + 2)
            case _:
                assert_never(node)

    walk(root, 0)
    return "\n".join(lines) + "\n"
