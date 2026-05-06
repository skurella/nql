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
class ScalarTypeExpr(Node):
    """A bare type name — `int`, `float`, `text`, `bool`, `dyn`."""

    name: str


@dataclass(eq=False)
class FieldTypeExpr:
    """A `name: type` entry inside a struct type expression."""

    span: Span
    name: str
    type_expr: TypeExpr


@dataclass(eq=False)
class StructTypeExpr(Node):
    """A struct type expression `{name: type, ...}`. Mirrors struct value
    syntax so the cast target reads like a worked example: `{name: text,
    age: int}` casts to a struct with those exact fields."""

    fields: list[FieldTypeExpr]


@dataclass(eq=False)
class ArrayTypeExpr(Node):
    """A list/table type expression `[T]`. Represents "a list of T". When
    the operand has cardinality, the outermost `[]` consumes that axis;
    otherwise the annotator mints a fresh alignment. A typed table is
    just the array-of-struct case `[{...}]`."""

    element: TypeExpr


TypeExpr = ScalarTypeExpr | StructTypeExpr | ArrayTypeExpr


@dataclass(eq=False)
class Cast(Node):
    """A postfix type cast `expr::type`. The annotator decides whether the
    cast is a static no-op (matching types), a widen to dyn (any → dyn),
    or a runtime-checked narrow (dyn → typed). The LQP builder emits a
    CastNode either way; the executor only does work for the narrowing
    case."""

    operand: Expression
    target: TypeExpr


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
class GroupBy(Node):
    """A postfix grouping expression, e.g. `customers.group_by(age)`.
    Keys are structural references to fields on the grouped input — `BareField`
    for a named key, `Star` to expand to every input field this construct has
    not already named. The output contains key fields plus `value`, a nested
    table of non-key input fields for each group."""

    obj: Expression
    keys: list[GroupByKey]


@dataclass(eq=False)
class NameRef(Node):
    """A bare identifier used as an expression (e.g. `a` in `{a: 1, b: a + 1}`).
    Resolves by walking the full scope stack innermost → outermost."""

    name: str


@dataclass(eq=False)
class BareField(Node):
    """A name used as a structural reference to a field on the immediate
    input — appears as a projection item (the `x` in `{x: 1, y: 2}{x}`) or
    as a `group_by` key (the `age` in `customers.group_by(age)`). Resolves
    only against the input frame, never against surrounding scope."""

    name: str


@dataclass(eq=False)
class ComputedField(Node):
    """A `name: expr` item in a projection — defines a new output field
    whose value is computed from the projection's scope."""

    name: str
    expr: Expression


@dataclass(eq=False)
class Star(Node):
    """The `*` item — appears in projections and `group_by` key lists.
    Expands to every input field this construct has not already emitted
    (skip-already-seen). When `*` is the only item, this degenerates to
    "every input field"."""

    pass


ProjectionItem = BareField | ComputedField | Star
GroupByKey = BareField | Star


@dataclass(eq=False)
class Projection(Node):
    """A `<input>{<items>}` expression. Each item produces an output field;
    the input frame and the growing output frame are both visible to
    computed-field expressions, but names do not walk past this boundary."""

    obj: Expression
    items: list[ProjectionItem]


Expression = (
    Literal
    | StructLiteral
    | FieldAccess
    | Cast
    | BinaryExpr
    | UnaryExpr
    | Filter
    | GroupBy
    | NameRef
    | Projection
)
