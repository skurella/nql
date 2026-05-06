from __future__ import annotations

from dataclasses import dataclass

from nql.span import Span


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
class FieldLiteral(Node):
    """A `name: value` pair inside a struct literal body. Not an expression
    itself — only appears as a child of `StructLiteral`."""

    name: str
    value: Expression


@dataclass(eq=False)
class StructLiteral(Node):
    """A struct literal, e.g. `{name: "Alice", age: 42}`. Fields are ordered
    and each may reference earlier siblings by name."""

    fields: list[FieldLiteral]


@dataclass(eq=False)
class FieldAccess(Node):
    """A dot-access into a struct value, e.g. `{x: 1}.x`. `obj` may be any
    expression that evaluates to a struct."""

    obj: Expression
    name: str


@dataclass(eq=False)
class BinaryExpr(Node):
    """An infix arithmetic expression. `op` is the source operator symbol;
    the annotator looks it up in `BINARY_OPS` to find the typing rule."""

    op: str  # "+", "-", "*", "/"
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


@dataclass(eq=False)
class NameRef(Node):
    """A bare identifier used as an expression (e.g. `a` in `{a: 1, b: a + 1}`).
    Resolves by walking the full scope stack innermost → outermost."""

    name: str


@dataclass(eq=False)
class BareField(Node):
    """A name appearing as a projection item (the `x` in `{x: 1, y: 2}{x}`).
    Structural pass-through — resolves only against the projection's input
    frame, never against surrounding scope."""

    name: str


@dataclass(eq=False)
class ComputedField(Node):
    """A `name: expr` item in a projection — defines a new output field
    whose value is computed from the projection's scope."""

    name: str
    expr: Expression


@dataclass(eq=False)
class Star(Node):
    """The `*` projection item. Expands to every input field the projection
    has not already emitted (skip-already-seen)."""

    pass


ProjectionItem = BareField | ComputedField | Star


@dataclass(eq=False)
class Projection(Node):
    """A `<input>{<items>}` expression. Each item produces an output field;
    the input frame and the growing output frame are both visible to
    computed-field expressions, but names do not walk past this boundary."""

    obj: Expression
    items: list[ProjectionItem]


Expression = (
    Literal | StructLiteral | FieldAccess | BinaryExpr | UnaryExpr | Filter | NameRef | Projection
)
