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
class NamedField(Node):
    """A `name: expr` field of a struct. Shorthand
    `{x}` desugars to `{x: x}` at parse time."""

    name: str
    expr: Expression


@dataclass(eq=False)
class Star(Node):
    """The `*` field of a struct. It expands to every field of the struct's
    input that the struct has not already emitted (skip-already-seen); a
    struct literal has no input, so there it expands nothing."""

    pass


Field = NamedField | Star


@dataclass(eq=False)
class Struct(Node):
    """A struct `{[binder =>] fields}`: a struct literal such as
    `{name: "Alice", age: 42}`, the struct of a projection `x.{...}`, or a
    function argument such as `group`'s `by:`. Fields are ordered and each
    may reference earlier siblings by name. A binder names the input of a
    projection's or function argument's struct; a struct literal has no
    input and takes none (docs/scope.md)."""

    fields: list[Field]
    binder: Binder | None = None


@dataclass(eq=False)
class Dot(Node):
    """`source.body`: `body` is built once per immediate element of
    `source` (docs/scope.md). Dots group to the right, so `x.a.b` is
    `Dot(x, Dot(a, b))`, and a bracket binds tighter, so `x.a[p]` is
    `Dot(x, Bracket(a, p))`. A body starts with the step applied to each
    element (`first_step`): a `FieldAccess`, `StructProjection` or
    `ValueProjection`. A parenthesized source is a single expression:
    `(x.a).b` is `Dot(Dot(x, a), b)`.

    Every node of a body spans from the start of the outermost dot it is
    under to its own end: in `x.a.b`, `a` spans `x.a`."""

    source: Expression
    body: Expression


@dataclass(eq=False)
class FieldAccess(Node):
    """The step `.name`, e.g. the `x` in `{x: 1}.x`: reads a field of each
    element."""

    name: str


@dataclass(eq=False)
class BinaryExpr(Node):
    """An infix arithmetic expression. `op` is the source operator symbol;
    the LQP builder looks it up in the `FunctionCatalog` to find the typing
    rule."""

    op: str  # "+", "-", "*", "/", "//", "%"
    left: Expression
    right: Expression


@dataclass(eq=False)
class UnaryExpr(Node):
    """A prefix expression — currently only unary minus."""

    op: str  # "-"
    operand: Expression


@dataclass(eq=False)
class Binder(Node):
    """`name =>` at the start of a `{ }` struct, a `.( )` body, a bracket's
    expression or a pipe's body: it names what the struct or body is applied
    to, instead of `it` (docs/scope.md). `name` is the bound name."""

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
    """A `<input> | <body>` expression; see docs/scope.md for its scoping."""

    input: Expression
    body: Expression
    binder: Binder | None = None


@dataclass(eq=False)
class StructProjection(Node):
    """The step `.{<fields>}`, a struct projection: `struct` applied to each
    element. Compare a value projection, `.(<expr>)`."""

    struct: Struct
    # The struct projection's own text, `.{...}`.
    suffix_span: Span


@dataclass(eq=False)
class ValueProjection(Node):
    """The step `.(<expr>)`, a value projection (docs/scope.md)."""

    expr: Expression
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


Expression = (
    Literal
    | Struct
    | Dot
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
)


def first_step(body: Expression) -> FieldAccess | StructProjection | ValueProjection:
    """The step at the left end of `body`, the body of a dot `Dot(source,
    body)`: the one step that reads the elements of `source`. It is a field
    access, struct projection or value projection; the rest of the body, the
    brackets and dots around it, applies to what that step gives.

    Dots and brackets group to the right, so the first step is found by
    going down through the source of each inner dot and the operand of each
    bracket. For `x.a[p].b`, the body of the dot after `x`
    is `Dot(Bracket(a, p), b)`, and its first step is `.a`: `.a` reads each
    element of `x`, the bracket filters what `.a` gives, and `.b` applies
    to each element of that. More examples, each for the dot after `x`:

    - `x.a` and `x.a.b`: `.a`;
    - `x.{c}.b` and `x.{c}[p]`: `.{c}`;
    - `x.(e).b` and `x.(e)[p][q]`: `.(e)`;
    - `x[p].a`: `.a`, since `x[p]` is the dot's source;
    - `(x.a).b`: `.b`, since `(x.a)` is the dot's source.

    The LQP builder asks for it to tell a step that binds the elements, a
    struct or value projection, from a field access."""
    match body:
        case Dot(source=source):
            return first_step(source)
        case Bracket(operand=operand):
            return first_step(operand)
        case FieldAccess() | StructProjection() | ValueProjection():
            return body
        case _:
            raise AssertionError(f"a dot's body starts with a step, not {body!r}")


def implied_name(expr: Expression) -> str | None:
    """The field name a keyless field (one without `name:`) takes from `expr`, or None if
    it implies none: `a` is `a`; `x.{...}`, `x[p]` and `x!` keep the name of `x`.
    Anything else names nothing, including a field step `x.b` and `it`."""
    match expr:
        case NameRef(name=name):
            return name if name != IT else None
        case AssertPresent(operand=operand) | Bracket(operand=operand):
            return implied_name(operand)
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
