import ast as _ast
import re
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
    Binder,
    BodyItem,
    Bracket,
    Call,
    Expression,
    FieldAccess,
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

    @v_args(meta=True)
    def struct(self, meta: Meta, children: list[object]) -> StructLiteral:
        binder = cast(Binder | None, children[0])
        fields = cast("list[BodyItem]", children[1])
        return StructLiteral(span=Span(meta.start_pos, meta.end_pos), fields=fields, binder=binder)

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

    def binder(self, children: list[Token]) -> Binder:
        name_tok = children[0]
        return Binder(span=self._to_span(name_tok), name=str(name_tok))

    @v_args(meta=True)
    def pipe(self, meta: Meta, children: list[object]) -> Pipe:
        piped = cast(Expression, children[0])
        binder = cast(Binder | None, children[1])
        body = cast(Expression, children[2])
        return Pipe(span=self._meta_span(meta), input=piped, body=body, binder=binder)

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
        return FieldAccess(span=self._meta_span(meta), obj=obj, name=str(name_tok))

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
        struct = cast(StructLiteral, children[2])
        return Projection(
            span=self._meta_span(meta),
            obj=obj,
            struct=struct,
            suffix_span=self._operator_span(dot, meta),
        )

    @v_args(meta=True)
    def value_projection(self, meta: Meta, children: list[object]) -> ValueProjection:
        obj = cast(Expression, children[0])
        binder = cast(Binder | None, children[1])
        expr = cast(Expression, children[2])
        return ValueProjection(span=self._meta_span(meta), obj=obj, expr=expr, binder=binder)

    @v_args(meta=True)
    def bracket(self, meta: Meta, children: list[object]) -> Bracket:
        obj = cast(Expression, children[0])
        open_bracket = cast(Token, children[1])
        binder = cast(Binder | None, children[2])
        expr = cast(Expression, children[3])
        return Bracket(
            span=self._meta_span(meta),
            obj=obj,
            expr=expr,
            suffix_span=self._operator_span(open_bracket, meta),
            binder=binder,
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
            # An absent `[binder]` is a None child, so transformers read fixed positions.
            maybe_placeholders=True,
        )
        self._transformer = _Transformer()

    def parse(self, source: str) -> Expression:
        if not source.strip():
            raise ParseError("empty input", Span(0, 0))
        try:
            tree = self._lark.parse(source)  # pyright: ignore[reportUnknownMemberType]
            return cast(Expression, self._transformer.transform(tree))  # pyright: ignore[reportUnknownMemberType]
        except UnexpectedInput as e:
            span = _error_span(e, source)
            message = _misplaced_binder_message(e, source) or _unexpected_input_summary(e)
            message = f"{message} at {_line_column(source, span.start)}"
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


# The grammar's keyword terminals (grammar.lark).
_KEYWORDS = frozenset({"true", "false", "and", "or", "not"})


def _misplaced_binder_message(error: UnexpectedInput, source: str) -> str | None:
    """The message for `name =>` where no binder is allowed, or None. There
    the lexer reads `=>` as `=` then `>`, so the parser stops at a `>` that
    directly follows `=`. A name (not a keyword, not a field after `.`)
    must come before the `=`. With no space after the `>` either, the text
    may be a mistyped `>=`."""
    if not isinstance(error, UnexpectedToken):
        return None
    token = cast(Token, cast(Any, error).token)
    position = token.start_pos
    if str(token) != ">" or position is None or position < 2 or source[position - 1] != "=":
        return None
    name = re.search(r"(?<!\w)([A-Za-z_]\w*)\s*$", source[: position - 1])
    if name is None or name.group(1) in _KEYWORDS:
        return None
    if source[: name.start()].rstrip().endswith("."):
        return None  # a field, `a.b =>`
    message = "a binder (`name =>`) is not allowed here"
    after = source[position + 1 : position + 2]
    if after and not after.isspace() and after not in ")]},|":
        message += "; did you mean '>='?"
    return message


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
