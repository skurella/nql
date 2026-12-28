import ast as _ast
import pathlib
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
    AssertPresent,
    BinaryExpr,
    Binder,
    Bracket,
    Call,
    Cast,
    Coalesce,
    Dot,
    Each,
    Expression,
    Field,
    FieldAccess,
    ListLiteral,
    Literal,
    NamedArgument,
    NamedField,
    NameRef,
    Pipe,
    Star,
    Step,
    Struct,
    StructProjection,
    UnaryExpr,
    ValueProjection,
    implied_name,
)
from nql.span import Span


def _span_from(node: Expression, start: int) -> None:
    """Move the start of `node`'s span to `start`, and that of each dot,
    bracket and step of the body under it, but not of what a step or a
    bracket's expression contains."""
    node.span = Span(start, node.span.end)
    match node:
        case Dot(source=source, body=body):
            _span_from(source, start)
            _span_from(body, start)
        case Bracket(operand=operand):
            _span_from(operand, start)
        case FieldAccess() | StructProjection() | ValueProjection():
            pass
        case _:
            raise AssertionError(f"a dot's body is made of steps, brackets and dots, not {node!r}")


class _Transformer(Transformer):  # pyright: ignore[reportMissingTypeArgument]
    @staticmethod
    def _to_span(tok: Token) -> Span:
        assert tok.start_pos is not None
        assert tok.end_pos is not None
        return Span(tok.start_pos, tok.end_pos)

    def int_literal(self, children: list[Token]) -> Literal:
        tok = children[0]
        return Literal(span=self._to_span(tok), value=int(tok), form="int")

    def float_literal(self, children: list[Token]) -> Literal:
        tok = children[0]
        return Literal(span=self._to_span(tok), value=float(tok), form="float")

    def text_literal(self, children: list[Token]) -> Literal:
        tok = children[0]
        return Literal(
            span=self._to_span(tok), value=cast(str, _ast.literal_eval(str(tok))), form="text"
        )

    def bool_literal(self, children: list[Token]) -> Literal:
        tok = children[0]
        return Literal(span=self._to_span(tok), value=str(tok) == "true", form="bool")

    @classmethod
    def _reject_it(cls, name_tok: Token, what: str) -> None:
        if str(name_tok) == IT:
            raise ParseError(
                f"'it' is a reserved word and cannot name {what}", cls._to_span(name_tok)
            )

    @v_args(meta=True)
    def named_field(self, meta: Meta, children: list[object]) -> NamedField:
        name_tok = cast(Token, children[0])
        self._reject_it(name_tok, "a field")
        expr = cast(Expression, children[1])
        return NamedField(span=self._meta_span(meta), name=str(name_tok), expr=expr)

    @v_args(meta=True)
    def keyless_field(self, meta: Meta, children: list[object]) -> NamedField:
        expr = cast(Expression, children[0])
        name = implied_name(expr)
        if name is None:
            raise ParseError(
                "could not infer the name of the field; give it a name, e.g. {n: ...}",
                Span(meta.start_pos, meta.end_pos),
            )
        return NamedField(span=self._meta_span(meta), name=name, expr=expr)

    def fields(self, children: list[Field]) -> list[Field]:
        return list(children)

    @v_args(meta=True)
    def struct(self, meta: Meta, children: list[object]) -> Struct:
        binder = cast(Binder | None, children[0])
        fields = cast("list[Field]", children[1])
        return Struct(span=Span(meta.start_pos, meta.end_pos), fields=fields, binder=binder)

    def elements(self, children: list[Expression]) -> list[Expression]:
        return list(children)

    @v_args(meta=True)
    def list_literal(self, meta: Meta, children: list[object]) -> ListLiteral:
        elements = cast("list[Expression] | None", children[0])
        return ListLiteral(span=Span(meta.start_pos, meta.end_pos), elements=elements or [])

    # Composite nodes span their rule's whole match (`meta`), not their
    # operands' spans: parentheses make no AST node, so `(1 + 2) * 3` must
    # take its start from the rule to include the opening parenthesis.
    @staticmethod
    def _meta_span(meta: Meta) -> Span:
        return Span(meta.start_pos, meta.end_pos)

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
    def floordiv(self, meta: Meta, children: list[object]) -> BinaryExpr:
        return self._binary("//", meta, children)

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
    def coalesce(self, meta: Meta, children: list[object]) -> Coalesce:
        value = cast(Expression, children[0])
        fallback = cast(Expression, children[1])
        return Coalesce(span=self._meta_span(meta), value=value, fallback=fallback)

    @v_args(meta=True)
    def assert_present(self, meta: Meta, children: list[object]) -> AssertPresent:
        operand = cast(Expression, children[0])
        return AssertPresent(span=self._meta_span(meta), operand=operand)

    @v_args(meta=True)
    def cast(self, meta: Meta, children: list[object]) -> Cast:
        operand = cast(Expression, children[0])
        target = cast(Expression, children[1])
        return Cast(span=self._meta_span(meta), operand=operand, target=target, cast_if=False)

    @v_args(meta=True)
    def cast_if(self, meta: Meta, children: list[object]) -> Cast:
        operand = cast(Expression, children[0])
        target = cast(Expression, children[1])
        return Cast(span=self._meta_span(meta), operand=operand, target=target, cast_if=True)

    @v_args(meta=True)
    def optional_type(self, meta: Meta, children: list[object]) -> UnaryExpr:
        operand = cast(Expression, children[0])
        return UnaryExpr(span=self._meta_span(meta), op="?", operand=operand)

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
    def dot(self, meta: Meta, children: list[object]) -> Dot:
        source = cast(Expression, children[0])
        body = cast(Expression, children[1])
        # Both grammar rules that build a dot come here. Every node of the
        # body spans from the dot's start, which includes a parenthesized
        # source's `(`.
        _span_from(body, meta.start_pos)
        return Dot(span=self._meta_span(meta), source=source, body=body)

    @v_args(meta=True)
    def each(self, meta: Meta, children: list[object]) -> Each:
        path = self._meta_span(meta)
        source = cast(Expression, children[0])
        arrow = cast(Token, children[1])
        step = cast(Step, children[2])

        # The step spans the whole path, as the last step of a dot does, and a
        # projection's own text starts at the `->`.
        step.span = path
        match step:
            case StructProjection() | ValueProjection():
                step.suffix_span = Span(self._to_span(arrow).start, path.end)
            case FieldAccess():
                pass
        return Each(span=path, source=source, step=step)

    @v_args(meta=True)
    def list_step(self, meta: Meta, children: list[object]) -> ValueProjection:
        own = self._meta_span(meta)
        binder = cast(Binder | None, children[1])
        elements = cast("list[Expression] | None", children[2])
        expr = ListLiteral(span=own, elements=elements or [])
        return ValueProjection(span=own, expr=expr, suffix_span=own, binder=binder)

    @v_args(meta=True)
    def struct_projection(self, meta: Meta, children: list[Struct]) -> StructProjection:
        own = self._meta_span(meta)
        return StructProjection(span=own, struct=children[0], suffix_span=own)

    @v_args(meta=True)
    def field_access(self, meta: Meta, children: list[Token]) -> FieldAccess:
        return FieldAccess(span=self._meta_span(meta), name=str(children[0]))

    def name_ref(self, children: list[Token]) -> NameRef:
        tok = children[0]
        return NameRef(span=self._to_span(tok), name=str(tok))

    @v_args(meta=True)
    def star(self, meta: Meta, children: list[object]) -> Star:
        return Star(span=Span(meta.start_pos, meta.end_pos))

    @v_args(meta=True)
    def value_projection(self, meta: Meta, children: list[object]) -> ValueProjection:
        own = self._meta_span(meta)
        binder = cast(Binder | None, children[0])
        expr = cast(Expression, children[1])
        return ValueProjection(span=own, expr=expr, suffix_span=own, binder=binder)

    @v_args(meta=True)
    def bracket(self, meta: Meta, children: list[object]) -> Bracket:
        own = self._meta_span(meta)
        operand = cast(Expression, children[0])
        open_bracket = cast(Token, children[1])
        binder = cast(Binder | None, children[2])
        expr = cast(Expression, children[3])
        return Bracket(
            span=own,
            operand=operand,
            expr=expr,
            suffix_span=Span(self._to_span(open_bracket).start, own.end),
            binder=binder,
        )

    @v_args(meta=True)
    def named_arg(self, meta: Meta, children: list[object]) -> NamedArgument:
        name_tok = cast(Token, children[0])
        self._reject_it(name_tok, "an argument")
        expr = cast(Expression, children[1])
        return NamedArgument(span=self._meta_span(meta), name=str(name_tok), expr=expr)

    def call_args(self, children: list[object]) -> list[object]:
        return list(children)

    @v_args(meta=True)
    def call(self, meta: Meta, children: list[object]) -> Call:
        name_tok = cast(Token, children[0])
        self._reject_it(name_tok, "a function")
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
            (pathlib.Path(__file__).parent / "grammar.lark").read_text(),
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
            end = self._end_of_tokens(source)
            if end == 0:
                raise ParseError("empty input", Span(0, 0)) from None
            span = _error_span(e, end)
            message = f"{_unexpected_input_summary(e)} at {_line_column(source, span.start)}"
            raise ParseError(message, span) from e
        except VisitError as e:
            if isinstance(e.orig_exc, ParseError):
                raise e.orig_exc from None
            raise

    def _end_of_tokens(self, source: str) -> int:
        """Where the last token ends, past trailing whitespace and comments;
        0 if there is no token. If the source does not lex, the end of its
        text without trailing whitespace: the parse has then reported the
        unexpected character, whose span does not use this."""
        end = 0
        try:
            for token in self._lark.lex(source):  # pyright: ignore[reportUnknownMemberType]
                end = cast(int, token.end_pos)
        except UnexpectedInput:
            return len(source.rstrip())
        return end


def _error_span(error: UnexpectedInput, end: int) -> Span:
    """The offending input: the whole unexpected token, one unexpected
    character, or a zero-width span at `end`, just past the last token, at
    end of input. (Lark reports end of input at the last token's position,
    not past it.)"""
    if isinstance(error, UnexpectedEOF) or (
        isinstance(error, UnexpectedToken) and cast(Token, cast(Any, error).token).type == "$END"
    ):
        return Span(end, end)
    if isinstance(error, UnexpectedToken):
        token = cast(Token, cast(Any, error).token)
        if token.start_pos is not None and token.end_pos is not None:
            return Span(token.start_pos, token.end_pos)
    position = getattr(error, "pos_in_stream", None)
    if not isinstance(position, int):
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
