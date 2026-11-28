from __future__ import annotations

from typing import assert_never

from nql.planner import ast


def format_ast(root: ast.Expression) -> str:
    """Serialize an AST to an indented tree. Each node shows its kind, any
    name/value/op it carries, and its source span. Children are indented."""
    lines: list[str] = []

    def span(node: ast.Node) -> str:
        return f"@{node.span.start}:{node.span.end}"

    def write_binder(binder: ast.Binder | None, indent: int) -> None:
        if binder is not None:
            lines.append(f'{" " * indent}  binder "{binder.name}" {span(binder)}')

    def walk(
        node: ast.Expression | ast.Step | ast.Field | ast.NamedArgument,
        indent: int,
    ) -> None:
        prefix = " " * indent
        match node:
            case ast.Literal(value=value):
                lines.append(f"{prefix}literal {repr(value)} {span(node)}")
            case ast.NamedField(name=name, expr=expr):
                lines.append(f'{prefix}named_field "{name}" {span(node)}')
                walk(expr, indent + 2)
            case ast.Struct(fields=fields, binder=binder):
                lines.append(f"{prefix}struct {span(node)}")
                write_binder(binder, indent)
                for field in fields:
                    walk(field, indent + 2)
            case ast.Path(start=start, steps=steps):
                lines.append(f"{prefix}path {span(node)}")
                walk(start, indent + 2)
                for step in steps:
                    walk(step, indent + 2)
            case ast.FieldAccess(name=name):
                lines.append(f'{prefix}field_access "{name}" {span(node)}')
            case ast.StructProjection(struct=struct):
                lines.append(f"{prefix}struct_projection {span(node)}")
                walk(struct, indent + 2)
            case ast.BinaryExpr(op=operator, left=left, right=right):
                lines.append(f"{prefix}binary_expr {operator} {span(node)}")
                walk(left, indent + 2)
                walk(right, indent + 2)
            case ast.UnaryExpr(op=operator, operand=operand):
                lines.append(f"{prefix}unary_expr {operator} {span(node)}")
                walk(operand, indent + 2)
            case ast.Coalesce(value=value, fallback=fallback):
                lines.append(f"{prefix}coalesce {span(node)}")
                walk(value, indent + 2)
                walk(fallback, indent + 2)
            case ast.AssertPresent(operand=operand):
                lines.append(f"{prefix}assert_present {span(node)}")
                walk(operand, indent + 2)
            case ast.Bracket(expr=expr, binder=binder):
                lines.append(f"{prefix}bracket {span(node)}")
                write_binder(binder, indent)
                walk(expr, indent + 2)
            case ast.Call(name=name, args=args, named_args=named_args):
                lines.append(f'{prefix}call "{name}" {span(node)}')
                for arg in [*args, *named_args]:
                    walk(arg, indent + 2)
            case ast.NamedArgument(name=name, expr=expr):
                lines.append(f'{prefix}named_arg "{name}" {span(node)}')
                walk(expr, indent + 2)
            case ast.NameRef(name=name):
                lines.append(f'{prefix}name_ref "{name}" {span(node)}')
            case ast.Star():
                lines.append(f"{prefix}star {span(node)}")
            case ast.Pipe(input=input, body=body, binder=binder):
                lines.append(f"{prefix}pipe {span(node)}")
                write_binder(binder, indent)
                lines.append(f"{prefix}  input:")
                walk(input, indent + 4)
                lines.append(f"{prefix}  body:")
                walk(body, indent + 4)
            case ast.ValueProjection(expr=expr, binder=binder):
                lines.append(f"{prefix}value_projection {span(node)}")
                write_binder(binder, indent)
                walk(expr, indent + 2)
            case ast.Cast(operand=operand, target=target, cast_if=cast_if):
                operator = "cast_if" if cast_if else "cast"
                lines.append(f"{prefix}{operator} {format_type_expr(target)} {span(node)}")
                walk(operand, indent + 2)
            case _:
                assert_never(node)

    walk(root, 0)
    return "\n".join(lines) + "\n"


def format_type_expr(node: ast.TypeExpr) -> str:
    """A cast's target as written: `list(struct{a: int?})`."""
    match node:
        case ast.TypeName(name=name):
            return name
        case ast.ListTypeExpr(element=element):
            return f"list({format_type_expr(element)})"
        case ast.OptionalTypeExpr(inner=inner):
            return f"{format_type_expr(inner)}?"
        case ast.StructTypeExpr(fields=fields):
            inner_text = ", ".join(f"{name}: {format_type_expr(t)}" for name, t in fields)
            return "struct{" + inner_text + "}"
