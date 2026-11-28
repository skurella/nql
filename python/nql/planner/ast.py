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
    struct literal's input is `{}`, so there it expands nothing."""

    pass


Field = NamedField | Star


@dataclass(eq=False)
class Struct(Node):
    """A struct `{[binder =>] fields}`: a struct literal such as
    `{name: "Alice", age: 42}`, the struct of a projection `x.{...}`, or a
    function argument such as `group`'s `by:`. Fields are ordered and each
    may reference earlier siblings by name. A binder names the struct's
    input (docs/scope.md)."""

    fields: list[Field]
    binder: Binder | None = None


@dataclass(eq=False)
class Path(Node):
    """`start` followed by `steps`, in source order: `x[p].a.{...}`. Each step
    is applied to each element of the value before it (docs/scope.md). A
    parenthesized path is a start: `(x.a).b` is the path `x.a` followed by
    `b`. Every step spans the path up to its end: in `x.a.b`, the step `a`
    spans `x.a`."""

    start: Expression
    steps: list[Step]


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
    """A postfix bracket `<input>[<expr>]`, e.g. `customers[age >= 18]`.
    `expr` is evaluated per element of the input; a bool `expr` makes the
    bracket a filter, keeping the elements for which it is true. The parser
    does not know `expr`'s type, so the LQP builder decides what the bracket
    does."""

    expr: Expression
    # The bracket's own text, `[...]`, without its input.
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


Step = FieldAccess | StructProjection | ValueProjection | Bracket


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
class TypeName(Node):
    """A named type in a cast's target: `int`, `float`, `text`, `bool`,
    `timestamp` or `dynamic`."""

    name: str


@dataclass(eq=False)
class ListTypeExpr(Node):
    """`list(element)` in a cast's target."""

    element: TypeExpr


@dataclass(eq=False)
class StructTypeExpr(Node):
    """`struct{name: T, ...}` in a cast's target."""

    fields: list[tuple[str, TypeExpr]]


@dataclass(eq=False)
class OptionalTypeExpr(Node):
    """`T?` in a cast's target."""

    inner: TypeExpr


TypeExpr = TypeName | ListTypeExpr | StructTypeExpr | OptionalTypeExpr


@dataclass(eq=False)
class Cast(Node):
    """`operand::target`, a cast, or `operand::?target`, a cast if (`cast_if`):
    each element of the operand converted to `target`. A cast raises where
    the operand is null and the target is not optional, or where the value
    does not convert; a cast if gives null there instead."""

    operand: Expression
    target: TypeExpr
    cast_if: bool


Expression = (
    Literal
    | Struct
    | Path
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
    it implies none: `a` is `a`; `x.{...}`, `x[p]` and a cast `x::T` keep the name of `x`.
    Anything else names nothing, including a field step `x.b` and `it`."""
    match expr:
        case NameRef(name=name):
            return name if name != IT else None
        case Path(start=start, steps=steps) if all(map(_keeps_name, steps)):
            return implied_name(start)
        case Cast(operand=operand):
            return implied_name(operand)
        case _:
            return None


def _keeps_name(step: Step) -> bool:
    """Whether a step keeps the name of what it follows: struct projections
    and brackets do."""
    match step:
        case StructProjection() | Bracket():
            return True
        case FieldAccess() | ValueProjection():
            return False
