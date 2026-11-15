from __future__ import annotations

from dataclasses import dataclass

from nql.span import Span

# The reserved name of the innermost bound input (docs/scope.md).
IT = "it"


@dataclass(eq=False)
class Node:
    """Base for every AST node. `span` records the source range so error
    messages can point back at the offending text."""

    span: Span


@dataclass(eq=False)
class Literal(Node):
    """A scalar literal — int, float, text, or bool."""

    value: int | float | str | bool


@dataclass(eq=False)
class StructItem(Node):
    """A `name: expr` item in a struct literal or projection. Shorthand
    `{x}` desugars to `{x: x}` at parse time."""

    name: str
    expr: Expression


@dataclass(eq=False)
class Star(Node):
    """The `*` item of a brace body. In a projection or a `by:` key list it
    expands to every input field the body has not already emitted
    (skip-already-seen); a struct literal elsewhere has no input, so the
    annotator rejects it there."""

    pass


BodyItem = StructItem | Star


@dataclass(eq=False)
class StructLiteral(Node):
    """A struct literal, e.g. `{name: "Alice", age: 42}`. Fields are ordered
    and each may reference earlier siblings by name."""

    fields: list[BodyItem]


@dataclass(eq=False)
class FieldAccess(Node):
    """A dot-access into a struct value, e.g. `{x: 1}.x`. `obj` may be any
    expression that evaluates to a struct."""

    obj: Expression
    name: str
    # `obj` was written in parentheses, which start a new chain
    # (docs/scope.md); the same field on the other postfix steps.
    parenthesized_obj: bool = False


@dataclass(eq=False)
class BinaryExpr(Node):
    """An infix arithmetic expression. `op` is the source operator symbol;
    the annotator looks it up in `BINARY_OPS` to find the typing rule."""

    op: str  # "+", "-", "*", "/", "%"
    left: Expression
    right: Expression


@dataclass(eq=False)
class UnaryExpr(Node):
    """A prefix expression — currently only unary minus."""

    op: str  # "-"
    operand: Expression


@dataclass(eq=False)
class Filter(Node):
    """A postfix filter expression, e.g. `customers[age >= 18]`.
    The predicate is evaluated against the input's cardinality and
    selects matching rows."""

    obj: Expression
    predicate: Expression
    # The filter's own text, `[...]`, without its input.
    suffix_span: Span
    parenthesized_obj: bool = False


@dataclass(eq=False)
class NamedArgument(Node):
    """A `name: expr` argument of a call, e.g. the `limit: 3` in `f(x, limit: 3)`."""

    name: str
    expr: Expression


@dataclass(eq=False)
class Call(Node):
    """A prefix function call, e.g. `count(customers)` or
    `group(orders, by: {status})`. Any name followed by `(` is a call, even
    when a field of that name is in scope; the parser does not know which
    functions exist or what arguments they take. The annotator resolves
    `name` to an aggregate or `group`, checks the arguments, and rejects
    unknown functions."""

    name: str
    args: list[Expression]
    named_args: list[NamedArgument]


@dataclass(eq=False)
class NameRef(Node):
    """A bare identifier used as an expression (e.g. `a` in `{a: 1, b: a + 1}`).
    Resolves by walking the full scope stack innermost → outermost; `it`
    resolves to its innermost binding."""

    name: str


@dataclass(eq=False)
class Projection(Node):
    """A `<input>.{<items>}` expression. Each item produces an output field;
    the input frame and the growing output frame are both visible to
    item expressions, but names do not walk past this boundary."""

    obj: Expression
    items: list[BodyItem]
    # The projection's own text, `.{...}`, without its input.
    suffix_span: Span
    parenthesized_obj: bool = False


@dataclass(eq=False)
class Pipe(Node):
    """A `<input> | <body>` expression; see docs/scope.md for its scoping."""

    input: Expression
    body: Expression


@dataclass(eq=False)
class ValueProjection(Node):
    """A `<input>.(<expr>)` expression, a value projection (docs/scope.md)."""

    obj: Expression
    expr: Expression
    parenthesized_obj: bool = False


Expression = (
    Literal
    | StructLiteral
    | FieldAccess
    | BinaryExpr
    | UnaryExpr
    | Filter
    | Call
    | NameRef
    | Projection
    | Pipe
    | ValueProjection
)

# The postfix steps that continue a chain (docs/scope.md).
ChainStep = FieldAccess | Filter | Projection | ValueProjection


def implied_name(expr: Expression) -> str | None:
    """The field name an item without `name:` takes from `expr`, or None if
    it implies none: `a` is `a`; `x.{...}` and `x[p]` keep the name of `x`.
    Anything else names nothing, including a field step `x.b` and `it`."""
    match expr:
        case NameRef(name=name):
            return name if name != IT else None
        case Projection(obj=obj) | Filter(obj=obj):
            return implied_name(obj)
        case _:
            return None
