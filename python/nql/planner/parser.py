import ast as _ast
from pathlib import Path
from typing import Any, cast

from lark import (
    Lark,
    Transformer,
    UnexpectedCharacters,
    UnexpectedEOF,
    UnexpectedInput,
    UnexpectedToken,
    v_args,  # pyright: ignore[reportUnknownVariableType]
)
from lark.exceptions import VisitError
from lark.lexer import Token
from lark.tree import Meta

from nql.errors import ParseError
from nql.planner.ast import (
    IT,
    BinaryExpr,
    BodyItem,
    Call,
    Expression,
    FieldAccess,
    Filter,
    Literal,
    NamedArgument,
    NameRef,
    Pipe,
    Projection,
    Star,
    StructItem,
    StructLiteral,
    UnaryExpr,
)
from nql.span import Span


class _Transformer(Transformer):  # pyright: ignore[reportMissingTypeArgument]
    def __init__(self, source: str) -> None:
        super().__init__()
        self._source = source

    @staticmethod
    def _to_span(tok: Token) -> Span:
        assert tok.start_pos is not None
        assert tok.end_pos is not None
        return Span(tok.start_pos, tok.end_pos)

    def int_literal(self, children: list[Token]) -> Literal:
        tok = children[0]
        return Literal(span=self._to_span(tok), value=int(tok))

    def float_literal(self, children: list[Token]) -> Literal:
        tok = children[0]
        return Literal(span=self._to_span(tok), value=float(tok))

    def text_literal(self, children: list[Token]) -> Literal:
        tok = children[0]
        return Literal(span=self._to_span(tok), value=cast(str, _ast.literal_eval(str(tok))))

    def bool_literal(self, children: list[Token]) -> Literal:
        tok = children[0]
        return Literal(span=self._to_span(tok), value=str(tok) == "true")

    @classmethod
    def _reject_it(cls, name_tok: Token, what: str) -> None:
        if str(name_tok) == IT:
            raise ParseError(
                f"'it' is a reserved word and cannot name a {what}", cls._to_span(name_tok)
            )

    def struct_item(self, children: list[object]) -> StructItem:
        name_tok = cast(Token, children[0])
        self._reject_it(name_tok, "field")
        expr = cast(Expression, children[1])
        assert name_tok.start_pos is not None
        return StructItem(
            span=Span(name_tok.start_pos, expr.span.end), name=str(name_tok), expr=expr
        )

    @v_args(meta=True)
    def keyless_item(self, meta: Meta, children: list[object]) -> StructItem:
        """An item without `name:` (docs/query-language.md, Project)."""
        expr = cast(Expression, children[0])
        path = expr.obj if isinstance(expr, Projection) else expr
        name = _path_name(path)
        # Lark drops parentheses from the tree, but the item's range keeps them.
        parenthesised = (meta.start_pos, meta.end_pos) != (expr.span.start, expr.span.end)
        if name is None or parenthesised:
            text = self._source[meta.start_pos : meta.end_pos]
            raise ParseError(
                f"could not infer the name of the field {text!r}: only a dotted path"
                f" such as a.b or a.b.{{...}} names its field; write {f'name: {text}'!r}",
                Span(meta.start_pos, meta.end_pos),
            )
        return StructItem(span=expr.span, name=name, expr=expr)

    def body_items(self, children: list[BodyItem]) -> list[BodyItem]:
        return list(children)

    @v_args(meta=True)
    def struct_literal(self, meta: Meta, children: list[list[BodyItem]]) -> StructLiteral:
        return StructLiteral(span=Span(meta.start_pos, meta.end_pos), fields=list(children[0]))

    def _binary(self, op: str, children: list[object]) -> BinaryExpr:
        left = cast(Expression, children[0])
        right = cast(Expression, children[1])
        return BinaryExpr(span=Span(left.span.start, right.span.end), op=op, left=left, right=right)

    def add(self, children: list[object]) -> BinaryExpr:
        return self._binary("+", children)

    def sub(self, children: list[object]) -> BinaryExpr:
        return self._binary("-", children)

    def mul(self, children: list[object]) -> BinaryExpr:
        return self._binary("*", children)

    def div(self, children: list[object]) -> BinaryExpr:
        return self._binary("/", children)

    def mod(self, children: list[object]) -> BinaryExpr:
        return self._binary("%", children)

    def comparison_expr(self, children: list[object]) -> BinaryExpr:
        operator = cast(Token, children[1])
        return self._binary(str(operator), [children[0], children[2]])

    def and_expr(self, children: list[object]) -> BinaryExpr:
        return self._binary("and", [children[0], children[2]])

    def or_expr(self, children: list[object]) -> BinaryExpr:
        return self._binary("or", [children[0], children[2]])

    def pipe(self, children: list[object]) -> Pipe:
        piped = cast(Expression, children[0])
        body = cast(Expression, children[1])
        return Pipe(span=Span(piped.span.start, body.span.end), input=piped, body=body)

    @v_args(meta=True)
    def neg(self, meta: Meta, children: list[object]) -> UnaryExpr:
        operand = cast(Expression, children[0])
        return UnaryExpr(span=Span(meta.start_pos, operand.span.end), op="-", operand=operand)

    @v_args(meta=True)
    def not_expr(self, meta: Meta, children: list[object]) -> UnaryExpr:
        operand = cast(Expression, children[1])
        return UnaryExpr(span=Span(meta.start_pos, operand.span.end), op="not", operand=operand)

    def field_access(self, children: list[object]) -> FieldAccess:
        obj = cast(Expression, children[0])
        name_tok = cast(Token, children[1])
        assert name_tok.end_pos is not None
        return FieldAccess(span=Span(obj.span.start, name_tok.end_pos), obj=obj, name=str(name_tok))

    def name_ref(self, children: list[Token]) -> NameRef:
        tok = children[0]
        return NameRef(span=self._to_span(tok), name=str(tok))

    @v_args(meta=True)
    def star(self, meta: Meta, children: list[object]) -> Star:
        return Star(span=Span(meta.start_pos, meta.end_pos))

    @v_args(meta=True)
    def projection(self, meta: Meta, children: list[object]) -> Projection:
        obj = cast(Expression, children[0])
        items = cast("list[BodyItem]", children[1])
        return Projection(span=Span(obj.span.start, meta.end_pos), obj=obj, items=items)

    @v_args(meta=True)
    def filter_expr(self, meta: Meta, children: list[object]) -> Filter:
        obj = cast(Expression, children[0])
        predicate = cast(Expression, children[1])
        return Filter(span=Span(obj.span.start, meta.end_pos), obj=obj, predicate=predicate)

    def named_arg(self, children: list[object]) -> NamedArgument:
        name_tok = cast(Token, children[0])
        expr = cast(Expression, children[1])
        assert name_tok.start_pos is not None
        return NamedArgument(
            span=Span(name_tok.start_pos, expr.span.end), name=str(name_tok), expr=expr
        )

    def call_args(self, children: list[object]) -> list[object]:
        return list(children)

    @v_args(meta=True)
    def call(self, meta: Meta, children: list[object]) -> Call:
        name_tok = cast(Token, children[0])
        self._reject_it(name_tok, "function")
        arguments = cast("list[Expression | NamedArgument]", children[1])
        return Call(
            span=Span(meta.start_pos, meta.end_pos),
            name=str(name_tok),
            args=[arg for arg in arguments if not isinstance(arg, NamedArgument)],
            named_args=[arg for arg in arguments if isinstance(arg, NamedArgument)],
        )


class Parser:
    def __init__(self) -> None:
        self._lark = Lark(
            (Path(__file__).parent / "grammar.lark").read_text(),
            parser="lalr",
            propagate_positions=True,
        )

    def parse(self, source: str) -> Expression:
        if not source.strip():
            raise ParseError("empty input", Span(0, 0))
        try:
            tree = self._lark.parse(source)  # pyright: ignore[reportUnknownMemberType]
            return cast(Expression, _Transformer(source).transform(tree))  # pyright: ignore[reportUnknownMemberType]
        except UnexpectedInput as e:
            pos = _error_position(e, source)
            message = _format_parse_error(e, source)
            raise ParseError(message, Span(pos, pos)) from e
        except VisitError as e:
            if isinstance(e.orig_exc, ParseError):
                raise e.orig_exc from None
            raise


def _path_name(expr: Expression) -> str | None:
    """The last name of `a.b.c`, or None if `expr` is not such a path. `it` is
    not a name, so a path cannot start or end with it."""
    match expr:
        case NameRef(name=name) if name != IT:
            return name
        case FieldAccess(obj=obj, name=name) if name != IT and _path_name(obj) is not None:
            return name
        case _:
            return None


def _error_position(error: UnexpectedInput, source: str) -> int:
    position = getattr(error, "pos_in_stream", None)
    if isinstance(position, int):
        return position
    return len(source)


def _format_parse_error(error: UnexpectedInput, source: str) -> str:
    location = _format_location(error)
    context = error.get_context(source).rstrip()
    message_lines = [f"{_unexpected_input_summary(error)}{location}"]
    if context:
        message_lines.extend(["", context])
    return "\n".join(message_lines)


def _format_location(error: UnexpectedInput) -> str:
    line = getattr(error, "line", None)
    column = getattr(error, "column", None)
    if isinstance(line, int) and isinstance(column, int):
        return f" at line {line}, column {column}"
    return ""


def _unexpected_input_summary(error: UnexpectedInput) -> str:
    if isinstance(error, UnexpectedCharacters):
        unexpected_character = cast(str, cast(Any, error).char)
        return f"unexpected character {unexpected_character!r}"
    if isinstance(error, UnexpectedEOF):
        return "unexpected end of input"
    if isinstance(error, UnexpectedToken):
        token = cast(Token, cast(Any, error).token)
        if token.type == "$END":
            return "unexpected end of input"
        return f"unexpected token {str(token)!r}"
    return "invalid syntax"
