from __future__ import annotations

from typing import assert_never

from nql.planner import ast
from nql.planner.lqp.builder import Builder
from nql.span import Span
from nql.types import NqlType


def typed_spans(root: ast.Expression, builder: Builder) -> list[tuple[Span, NqlType]]:
    """Every expression node of a built AST with its source span and
    inferred type, in pre-order. A body item (`name: value`) and a named
    argument (`by: {...}`) also get an entry, spanning name and value, with
    the value's type. A shorthand item spans only its value, which already
    has an entry, and a `*` item has none. A binder's name (`c` in
    `x.(c => ...)`) gets the type of the value it binds, the type `it` would
    have there."""
    entries: list[tuple[Span, NqlType]] = []

    def walk_binder(binder: ast.Binder | None) -> None:
        # `it =>` on a struct literal where no `it` is bound names nothing.
        if binder is not None and (binder.name != ast.IT or builder.has_built(binder)):
            entries.append((binder.span, builder.type_of(binder)))

    def walk(node: ast.Expression | ast.BodyItem | ast.NamedArgument) -> None:
        match node:
            case ast.StructItem(expr=expr) | ast.NamedArgument(expr=expr):
                if node.span != expr.span:
                    entries.append((node.span, builder.type_of(expr)))
                walk(expr)
                return
            case ast.Star():
                return
            case _:
                pass
        entries.append((node.span, builder.type_of(node)))
        match node:
            case ast.Literal() | ast.NameRef():
                pass
            case ast.StructLiteral(fields=fields, binder=binder):
                walk_binder(binder)
                for field in fields:
                    walk(field)
            case ast.FieldAccess(obj=obj) | ast.UnaryExpr(operand=obj):
                walk(obj)
            case ast.BinaryExpr(left=left, right=right):
                walk(left)
                walk(right)
            case ast.Bracket(obj=obj, expr=expr, binder=binder):
                walk(obj)
                walk_binder(binder)
                walk(expr)
            case ast.Call(args=args, named_args=named_args):
                for arg in [*args, *named_args]:
                    walk(arg)
            case ast.Projection(obj=obj, struct=struct):
                walk(obj)
                walk_binder(struct.binder)
                for field in struct.fields:
                    walk(field)
            case ast.Pipe(input=input_expr, body=body, binder=binder):
                walk(input_expr)
                walk_binder(binder)
                walk(body)
            case ast.ValueProjection(obj=obj, expr=expr, binder=binder):
                walk(obj)
                walk_binder(binder)
                walk(expr)
            case _:
                assert_never(node)

    walk(root)
    return entries
