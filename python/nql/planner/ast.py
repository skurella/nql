from __future__ import annotations

import typing
from dataclasses import dataclass

from nql.span import Span
from nql.types.catalog import CatalogLiteralForm

# The reserved name of the innermost bound input (docs/language/it-and-binders.md).
IT = "it"


@dataclass(eq=False)
class Node:
    """Base for every AST node. `span` records the source range so error
    messages can point back at the offending text."""

    span: Span


# How a literal is written: `3`, `3.0`, `"three"` or `true`. The type
# catalog gives each form but `bool` its type and value.
type LiteralForm = CatalogLiteralForm | typing.Literal["bool"]


@dataclass(eq=False)
class Literal(Node):
    """A scalar literal — int, float, text, or bool."""

    value: int | float | str | bool
    form: LiteralForm


@dataclass(eq=False)
class NamedField(Node):
    """A `name: expr` field of a struct. Shorthand
    `{x}` desugars to `{x: x}` at parse time."""

    name: str
    expr: Expression


@dataclass(eq=False)
class Star(Node):
    """The `*` field of a struct. It expands to every field of the
    innermost bound value, what `it` or the binder names, that the struct
    has not already emitted (skip-already-seen)."""

    pass


Field = NamedField | Star


@dataclass(eq=False)
class Struct(Node):
    """A struct `{[binder =>] fields}`: a struct literal such as
    `{name: "Alice", age: 42}`, the struct of a projection `x.{...}`, or a
    function argument such as `group`'s `by:`. Fields are ordered and each
    may reference earlier siblings by name. A binder names the input of a
    projection's or function argument's struct; a struct literal has no
    input and takes none (docs/language/structs.md)."""

    fields: list[Field]
    binder: Binder | None = None


@dataclass(eq=False)
class ListLiteral(Node):
    """A list literal `[e1, e2, ...]`: its elements, in the written order."""

    elements: list[Expression]


@dataclass(eq=False)
class Dot(Node):
    """`source.body`: `body` is built once per immediate element of
    `source` (docs/language/steps.md). Dots group to the right, so `x.a.b` is
    `Dot(x, Dot(a, b))`, and a bracket binds tighter, so `x.a[p]` is
    `Dot(x, Bracket(a, p))`. A body starts with the step applied to each
    element: a `FieldAccess`, `StructProjection` or `ValueProjection`. A
    parenthesized source is a single expression: `(x.a).b` is
    `Dot(Dot(x, a), b)`.

    Every node of a body spans from the start of the outermost dot it is
    under to its own end: in `x.a.b`, `a` spans `x.a`."""

    source: Expression
    body: Expression


@dataclass(eq=False)
class Each(Node):
    """`source->step`: `step` applied to each element of the list `source`,
    and the results put into one list (docs/language/steps.md). Unlike a
    dot's, `source` is the whole path before the `->`: `xs->a->b` is
    `Each(Each(xs, a), b)`."""

    source: Expression
    step: Step


@dataclass(eq=False)
class FieldAccess(Node):
    """The step `.name` or `->name`, e.g. the `x` in `{x: 1}.x`: reads a field
    of each element."""

    name: str


# The operators the grammar spells as keywords. As a call's name, `and(a, b)`,
# a keyword names no function.
KEYWORD_OPERATORS = frozenset({"and", "or", "not"})


@dataclass(eq=False)
class BinaryExpr(Node):
    """An infix expression. `op` is the operator's symbol or keyword; the
    LQP builder looks it up in the `FunctionCatalog`, as a scalar function
    of two arguments."""

    op: str  # "+", "-", "*", "/", "//", "%", a comparison, "and", "or"
    left: Expression
    right: Expression


@dataclass(eq=False)
class UnaryExpr(Node):
    """An operator with one operand: prefix `-` and `not`, and postfix `?`.
    `op` is looked up in the `FunctionCatalog`, as a scalar function of one
    argument."""

    op: str  # "-", "not", "?"
    operand: Expression


@dataclass(eq=False)
class Binder(Node):
    """`name =>` at the start of a `{ }` struct, a `( )` or `[ ]` step, a bracket's
    expression or a pipe's body: it names what the struct or body is applied
    to, instead of `it` (docs/language/it-and-binders.md). `name` is the bound name."""

    name: str


@dataclass(eq=False)
class Bracket(Node):
    """A postfix bracket `<operand>[<expr>]`, e.g. `customers[age >= 18]`.
    `operand` is what is immediately on its left: the step `.a` in `x.a[p]`,
    the whole expression in `x[p]` and `(x.a)[p]`. `expr` is evaluated per
    element of the operand; a bool `expr` makes the bracket a filter,
    keeping the elements for which it is true. The parser does not know
    `expr`'s type, so the LQP builder decides what the bracket does."""

    operand: Expression
    expr: Expression
    # The bracket's own text, `[...]`, without its operand.
    suffix_span: Span
    binder: Binder | None = None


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
    functions exist or what arguments they take. The LQP builder resolves
    `name` to a function in the `FunctionCatalog`, checks the arguments, and rejects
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
class Pipe(Node):
    """A `<input> | <body>` expression; see docs/language/pipe.md for its scoping."""

    input: Expression
    body: Expression
    binder: Binder | None = None


@dataclass(eq=False)
class StructProjection(Node):
    """The step `.{<fields>}` or `->{<fields>}`, a struct projection: `struct`
    applied to each element. Compare a value projection, `.(<expr>)`."""

    struct: Struct
    # The struct projection's own text, `.{...}` or `->{...}`.
    suffix_span: Span


@dataclass(eq=False)
class ValueProjection(Node):
    """The step `.(<expr>)` or `->(<expr>)`, a value projection
    (docs/language/projection.md). The step `->[...]` is one whose `expr` is
    that list literal."""

    expr: Expression
    # The value projection's own text, `.(...)`, `->(...)` or `->[...]`.
    suffix_span: Span
    binder: Binder | None = None


@dataclass(eq=False)
class Coalesce(Node):
    """`value ?? fallback`: `value` where it is present, otherwise
    `fallback`."""

    value: Expression
    fallback: Expression


@dataclass(eq=False)
class AssertPresent(Node):
    """`operand!`: the operand, which must be present; null is an execution
    error."""

    operand: Expression


@dataclass(eq=False)
class Cast(Node):
    """`operand::target` (`cast_if` false) or `operand::?target` (`cast_if`
    true): a cast of the operand to the type `target` names."""

    operand: Expression
    target: Expression
    cast_if: bool


# What `->` applies, and what a dot's body starts with.
type Step = FieldAccess | StructProjection | ValueProjection

Expression = (
    Literal
    | Struct
    | ListLiteral
    | Dot
    | Each
    | Bracket
    | FieldAccess
    | StructProjection
    | ValueProjection
    | BinaryExpr
    | UnaryExpr
    | Call
    | NameRef
    | Pipe
    | Coalesce
    | AssertPresent
    | Cast
)


def implied_name(expr: Expression) -> str | None:
    """The field name a keyless field (one without `name:`) takes from `expr`, or None if
    it implies none: `a` is `a`; `x.{...}`, `x->{...}`, `x[p]`, `x!` and `x::T` keep the name
    of `x`. Anything else names nothing, including a field step `x.b` and `it`."""
    match expr:
        case NameRef(name=name):
            return name if name != IT else None
        case AssertPresent(operand=operand) | Bracket(operand=operand) | Cast(operand=operand):
            return implied_name(operand)
        case Each(source=source, step=StructProjection()):
            return implied_name(source)
        case Dot(source=source, body=body) if _keeps_name(body):
            return implied_name(source)
        case _:
            return None


def _keeps_name(body: Expression) -> bool:
    """Whether a dot's body keeps the name of what it follows: struct
    projections and brackets do, and so does a dot whose source and body
    both keep it."""
    match body:
        case StructProjection():
            return True
        case FieldAccess() | ValueProjection():
            return False
        case Bracket(operand=operand):
            return _keeps_name(operand)
        case Dot(source=source, body=rest):
            return _keeps_name(source) and _keeps_name(rest)
        case _:
            raise AssertionError(f"a dot's body is made of steps, brackets and dots, not {body!r}")
