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
    ValueProjection,
    implied_name,
)
from nql.span import Span


class _Transformer(Transformer):  # pyright: ignore[reportMissingTypeArgument]
    def __init__(self) -> None:
        super().__init__()
        self.parenthesized_ids: set[int] = set()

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

    @v_args(meta=True)
    def struct_item(self, meta: Meta, children: list[object]) -> StructItem:
        name_tok = cast(Token, children[0])
        self._reject_it(name_tok, "field")
        expr = cast(Expression, children[1])
        return StructItem(span=self._meta_span(meta), name=str(name_tok), expr=expr)

    @v_args(meta=True)
    def keyless_item(self, meta: Meta, children: list[object]) -> StructItem:
        expr = cast(Expression, children[0])
        name = implied_name(expr)
        if name is None:
            raise ParseError(
                "could not infer the name of the field; give it a name, e.g. {n: ...}",
                Span(meta.start_pos, meta.end_pos),
            )
        return StructItem(span=self._meta_span(meta), name=name, expr=expr)

    def body_items(self, children: list[BodyItem]) -> list[BodyItem]:
        return list(children)

    @v_args(meta=True)
    def struct_literal(self, meta: Meta, children: list[list[BodyItem]]) -> StructLiteral:
        return StructLiteral(span=Span(meta.start_pos, meta.end_pos), fields=list(children[0]))

    # Composite nodes span their rule's whole match (`meta`), not their
    # operands' spans: parentheses make no AST node, so `(1 + 2) * 3` must
    # take its start from the rule to include the opening parenthesis.
    @staticmethod
    def _meta_span(meta: Meta) -> Span:
        return Span(meta.start_pos, meta.end_pos)

    @staticmethod
    def _operator_span(operator: Token, meta: Meta) -> Span:
        """A postfix's own text: from its operator (`.` or `[`) to its end."""
        assert operator.start_pos is not None
        return Span(operator.start_pos, meta.end_pos)

    def _binary(self, op: str, meta: Meta, children: list[object]) -> BinaryExpr:
        left = cast(Expression, children[0])
        right = cast(Expression, children[1])
        return BinaryExpr(span=self._meta_span(meta), op=op, left=left, right=right)

    @v_args(meta=True)
    def add(self, meta: Meta, children: list[object]) -> BinaryExpr:
        return self._binary("+", meta, children)

    @v_args(meta=True)
    def sub(self, meta: Meta, children: list[object]) -> BinaryExpr:
        return self._binary("-", meta, children)

    @v_args(meta=True)
    def mul(self, meta: Meta, children: list[object]) -> BinaryExpr:
        return self._binary("*", meta, children)

    @v_args(meta=True)
    def div(self, meta: Meta, children: list[object]) -> BinaryExpr:
        return self._binary("/", meta, children)

    @v_args(meta=True)
    def mod(self, meta: Meta, children: list[object]) -> BinaryExpr:
        return self._binary("%", meta, children)

    @v_args(meta=True)
    def comparison_expr(self, meta: Meta, children: list[object]) -> BinaryExpr:
        operator = cast(Token, children[1])
        return self._binary(str(operator), meta, [children[0], children[2]])

    @v_args(meta=True)
    def and_expr(self, meta: Meta, children: list[object]) -> BinaryExpr:
        return self._binary("and", meta, [children[0], children[2]])

    @v_args(meta=True)
    def or_expr(self, meta: Meta, children: list[object]) -> BinaryExpr:
        return self._binary("or", meta, [children[0], children[2]])

    @v_args(meta=True)
    def pipe(self, meta: Meta, children: list[object]) -> Pipe:
        piped = cast(Expression, children[0])
        body = cast(Expression, children[1])
        return Pipe(span=self._meta_span(meta), input=piped, body=body)

    @v_args(meta=True)
    def neg(self, meta: Meta, children: list[object]) -> UnaryExpr:
        operand = cast(Expression, children[0])
        return UnaryExpr(span=self._meta_span(meta), op="-", operand=operand)

    @v_args(meta=True)
    def not_expr(self, meta: Meta, children: list[object]) -> UnaryExpr:
        operand = cast(Expression, children[1])
        return UnaryExpr(span=self._meta_span(meta), op="not", operand=operand)

    @v_args(meta=True)
    def field_access(self, meta: Meta, children: list[object]) -> FieldAccess:
        obj = cast(Expression, children[0])
        name_tok = cast(Token, children[1])
        return FieldAccess(
            span=self._meta_span(meta),
            obj=obj,
            name=str(name_tok),
            parenthesized_obj=self._parenthesized(obj),
        )

    def parenthesized(self, children: list[object]) -> Expression:
        expr = cast(Expression, children[0])
        self.parenthesized_ids.add(id(expr))
        return expr

    def _parenthesized(self, obj: Expression) -> bool:
        return id(obj) in self.parenthesized_ids

    def name_ref(self, children: list[Token]) -> NameRef:
        tok = children[0]
        return NameRef(span=self._to_span(tok), name=str(tok))

    @v_args(meta=True)
    def star(self, meta: Meta, children: list[object]) -> Star:
        return Star(span=Span(meta.start_pos, meta.end_pos))

    @v_args(meta=True)
    def projection(self, meta: Meta, children: list[object]) -> Projection:
        obj = cast(Expression, children[0])
        dot = cast(Token, children[1])
        items = cast("list[BodyItem]", children[2])
        return Projection(
            span=self._meta_span(meta),
            obj=obj,
            items=items,
            suffix_span=self._operator_span(dot, meta),
            parenthesized_obj=self._parenthesized(obj),
        )

    @v_args(meta=True)
    def value_projection(self, meta: Meta, children: list[object]) -> ValueProjection:
        obj = cast(Expression, children[0])
        expr = cast(Expression, children[1])
        return ValueProjection(
            span=self._meta_span(meta),
            obj=obj,
            expr=expr,
            parenthesized_obj=self._parenthesized(obj),
        )

    @v_args(meta=True)
    def filter_expr(self, meta: Meta, children: list[object]) -> Filter:
        obj = cast(Expression, children[0])
        bracket = cast(Token, children[1])
        predicate = cast(Expression, children[2])
        return Filter(
            span=self._meta_span(meta),
            obj=obj,
            predicate=predicate,
            suffix_span=self._operator_span(bracket, meta),
            parenthesized_obj=self._parenthesized(obj),
        )

    @v_args(meta=True)
    def named_arg(self, meta: Meta, children: list[object]) -> NamedArgument:
        name_tok = cast(Token, children[0])
        expr = cast(Expression, children[1])
        return NamedArgument(span=self._meta_span(meta), name=str(name_tok), expr=expr)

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
        self._transformer = _Transformer()

    def parse(self, source: str) -> Expression:
        if not source.strip():
            raise ParseError("empty input", Span(0, 0))
        try:
            # The ids of nodes written in parentheses, for this parse only.
            self._transformer.parenthesized_ids = set()
            tree = self._lark.parse(source)  # pyright: ignore[reportUnknownMemberType]
            return cast(Expression, self._transformer.transform(tree))  # pyright: ignore[reportUnknownMemberType]
        except UnexpectedInput as e:
            span = _error_span(e, source)
            message = f"{_unexpected_input_summary(e)} at {_line_column(source, span.start)}"
            raise ParseError(message, span) from e
        except VisitError as e:
            if isinstance(e.orig_exc, ParseError):
                raise e.orig_exc from None
            raise


def _error_span(error: UnexpectedInput, source: str) -> Span:
    """The offending input: the whole unexpected token, one unexpected
    character, or a zero-width span just past the last token at end of input.
    (Lark reports end of input at the last token's position, not past it.)"""
    if isinstance(error, UnexpectedEOF) or (
        isinstance(error, UnexpectedToken) and cast(Token, cast(Any, error).token).type == "$END"
    ):
        end = len(source.rstrip())
        return Span(end, end)
    if isinstance(error, UnexpectedToken):
        token = cast(Token, cast(Any, error).token)
        if token.start_pos is not None and token.end_pos is not None:
            return Span(token.start_pos, token.end_pos)
    position = getattr(error, "pos_in_stream", None)
    if not isinstance(position, int):
        end = len(source.rstrip())
        return Span(end, end)
    if isinstance(error, UnexpectedCharacters):
        return Span(position, position + 1)
    return Span(position, position)


def _line_column(source: str, offset: int) -> str:
    """1-based line and column of `offset`, matching the error's span."""
    line_start = source.rfind("\n", 0, offset) + 1
    line = source.count("\n", 0, offset) + 1
    return f"line {line}, column {offset - line_start + 1}"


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
