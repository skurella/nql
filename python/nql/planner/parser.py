import ast as _ast
from pathlib import Path
from typing import cast

from lark import (
    Lark,
    Transformer,
    UnexpectedInput,
    v_args,  # pyright: ignore[reportUnknownVariableType]
)
from lark.lexer import Token
from lark.tree import Meta

from nql.errors import ParseError
from nql.planner.ast import (
    ArrayTypeExpr,
    BareField,
    BinaryExpr,
    Cast,
    ComputedField,
    Expression,
    FieldAccess,
    FieldLiteral,
    FieldTypeExpr,
    Filter,
    GroupBy,
    GroupByKey,
    Literal,
    NameRef,
    Projection,
    ProjectionItem,
    ScalarTypeExpr,
    Star,
    StructLiteral,
    StructTypeExpr,
    TypeExpr,
    UnaryExpr,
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

    def field_literal(self, children: list[object]) -> FieldLiteral:
        name_tok = cast(Token, children[0])
        value = cast(Expression, children[1])
        return FieldLiteral(span=self._to_span(name_tok), name=str(name_tok), value=value)

    @v_args(meta=True)
    def struct_literal(self, meta: Meta, children: list[FieldLiteral]) -> StructLiteral:
        return StructLiteral(span=Span(meta.start_pos, meta.end_pos), fields=list(children))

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

    def comparison_expr(self, children: list[object]) -> BinaryExpr:
        operator = cast(Token, children[1])
        return self._binary(str(operator), [children[0], children[2]])

    def and_expr(self, children: list[object]) -> BinaryExpr:
        return self._binary("and", [children[0], children[2]])

    def or_expr(self, children: list[object]) -> BinaryExpr:
        return self._binary("or", [children[0], children[2]])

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

    def cast(self, children: list[object]) -> Cast:
        operand = cast(Expression, children[0])
        target = cast(TypeExpr, children[1])
        return Cast(
            span=Span(operand.span.start, target.span.end),
            operand=operand,
            target=target,
        )

    def scalar_type_expr(self, children: list[Token]) -> ScalarTypeExpr:
        tok = children[0]
        return ScalarTypeExpr(span=self._to_span(tok), name=str(tok))

    def field_type_expr(self, children: list[object]) -> FieldTypeExpr:
        name_tok = cast(Token, children[0])
        type_expr = cast(TypeExpr, children[1])
        assert name_tok.start_pos is not None
        return FieldTypeExpr(
            span=Span(name_tok.start_pos, type_expr.span.end),
            name=str(name_tok),
            type_expr=type_expr,
        )

    @v_args(meta=True)
    def struct_type_expr(self, meta: Meta, children: list[FieldTypeExpr]) -> StructTypeExpr:
        return StructTypeExpr(
            span=Span(meta.start_pos, meta.end_pos),
            fields=list(children),
        )

    @v_args(meta=True)
    def array_type_expr(self, meta: Meta, children: list[object]) -> ArrayTypeExpr:
        element = cast(TypeExpr, children[0])
        return ArrayTypeExpr(span=Span(meta.start_pos, meta.end_pos), element=element)

    def name_ref(self, children: list[Token]) -> NameRef:
        tok = children[0]
        return NameRef(span=self._to_span(tok), name=str(tok))

    def bare_field(self, children: list[Token]) -> BareField:
        tok = children[0]
        return BareField(span=self._to_span(tok), name=str(tok))

    def computed_field(self, children: list[object]) -> ComputedField:
        name_tok = cast(Token, children[0])
        expr = cast(Expression, children[1])
        assert name_tok.start_pos is not None
        return ComputedField(
            span=Span(name_tok.start_pos, expr.span.end), name=str(name_tok), expr=expr
        )

    @v_args(meta=True)
    def star(self, meta: Meta, children: list[object]) -> Star:
        return Star(span=Span(meta.start_pos, meta.end_pos))

    def projection_items(self, children: list[ProjectionItem]) -> list[ProjectionItem]:
        return list(children)

    @v_args(meta=True)
    def projection(self, meta: Meta, children: list[object]) -> Projection:
        obj = cast(Expression, children[0])
        items = cast("list[ProjectionItem]", children[1])
        return Projection(span=Span(obj.span.start, meta.end_pos), obj=obj, items=items)

    @v_args(meta=True)
    def filter_expr(self, meta: Meta, children: list[object]) -> Filter:
        obj = cast(Expression, children[0])
        predicate = cast(Expression, children[1])
        return Filter(span=Span(obj.span.start, meta.end_pos), obj=obj, predicate=predicate)

    def group_by_args(self, children: list[GroupByKey]) -> list[GroupByKey]:
        return list(children)

    @v_args(meta=True)
    def group_by(self, meta: Meta, children: list[object]) -> GroupBy:
        obj = cast(Expression, children[0])
        keys = cast("list[GroupByKey]", children[1])
        return GroupBy(span=Span(obj.span.start, meta.end_pos), obj=obj, keys=keys)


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
            tree = self._lark.parse(source)  # pyright: ignore[reportUnknownMemberType]
            return cast(Expression, self._transformer.transform(tree))  # pyright: ignore[reportUnknownMemberType]
        except UnexpectedInput as e:
            pos: int = getattr(e, "pos_in_stream", None) or len(source)
            raise ParseError(e.get_context(source), Span(pos, pos)) from e
