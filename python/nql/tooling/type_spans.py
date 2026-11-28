from __future__ import annotations

from typing import assert_never

from nql.planner import ast
from nql.planner.lqp.builder import Builder
from nql.span import Span
from nql.types import NqlType


def typed_spans(root: ast.Expression, builder: Builder) -> list[tuple[Span, NqlType]]:
    """Every expression node of a built AST with its source span and
    inferred type, in pre-order. A named field (`name: value`) and a named
    argument (`by: {...}`) also get an entry, spanning name and value, with
    the value's type. A keyless field spans only its value, which already
    has an entry, and a `*` field has none. A binder's name (`c` in
    `x.(c => ...)`) gets the type of the value it binds, the type `it` would
    have there."""
    entries: list[tuple[Span, NqlType]] = []

    def walk_binder(binder: ast.Binder | None) -> None:
        if binder is not None:
            entries.append((binder.span, builder.type_of(binder)))

    def walk(node: ast.Expression | ast.Field | ast.NamedArgument) -> None:
        match node:
            case ast.NamedField(expr=expr) | ast.NamedArgument(expr=expr):
                if node.span != expr.span:
                    entries.append((node.span, builder.type_of(expr)))
                walk(expr)
                return
            case ast.Star():
                return
            case ast.Path(start=start, steps=steps):
                # Each step spans the path up to its end, the last first, then
                # the start, then what each step contains: outer spans before
                # the spans inside them, in `x.a.b` `x.a.b`, `x.a`, `x`.
                for step in reversed(steps):
                    entries.append((step.span, builder.type_of(step)))
                walk(start)
                for step in steps:
                    walk_step(step)
                return
            case _:
                pass
        entries.append((node.span, builder.type_of(node)))
        match node:
            case ast.Literal() | ast.NameRef():
                pass
            case ast.Struct(fields=fields, binder=binder):
                walk_binder(binder)
                for field in fields:
                    walk(field)
            case (
                ast.UnaryExpr(operand=operand)
                | ast.AssertPresent(operand=operand)
                | ast.Cast(operand=operand)
            ):
                walk(operand)
            case ast.BinaryExpr(left=left, right=right) | ast.Coalesce(value=left, fallback=right):
                walk(left)
                walk(right)
            case ast.Call(args=args, named_args=named_args):
                for arg in [*args, *named_args]:
                    walk(arg)
            case ast.Pipe(input=input_expr, body=body, binder=binder):
                walk(input_expr)
                walk_binder(binder)
                walk(body)
            case _:
                assert_never(node)

    def walk_step(step: ast.Step) -> None:
        """What a step contains."""
        match step:
            case ast.FieldAccess():
                pass
            case ast.StructProjection(struct=struct):
                walk_binder(struct.binder)
                for field in struct.fields:
                    walk(field)
            case (
                ast.ValueProjection(expr=expr, binder=binder)
                | ast.Bracket(expr=expr, binder=binder)
            ):
                walk_binder(binder)
                walk(expr)

    walk(root)
    return entries
