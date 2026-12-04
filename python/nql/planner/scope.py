from __future__ import annotations

from dataclasses import dataclass, field

from nql.catalog import SchemaCatalog
from nql.planner import ast, lqp
from nql.span import Span
from nql.types import NqlType, StructType, effective_field_type
from nql.types.cardinality import Cardinality, same_cardinality


@dataclass(frozen=True)
class Context:
    """The enclosing context `K` of an expression: it is built once per row
    of `K` (docs/scope.md). Each frame of a scope is paired with one: the
    context of what is built under the frame, which the frame's names are
    paired with.

    `input` is a node with one value per row of `K`: the input of the
    nearest projection, value projection, filter or `group` argument that
    encloses the expression in the query, or the donor that gives that
    input's rows. It is None outside all of them, where `K` is `()`. A name
    or literal lifted to the context is lifted to `input`, and a struct's
    projection takes it as its input."""

    input: lqp.LQPNode | None

    @property
    def cardinality(self) -> Cardinality:
        """`K`: the cardinality of `input`, or `()` without one."""
        return () if self.input is None else self.input.output_type.cardinality


@dataclass
class OutputFrame:
    """The growing output frame of a struct: a struct literal's, a
    projection's or a function argument's. Each entry maps a name to the LQP
    node built for it."""

    entries: list[tuple[str, lqp.LQPNode]] = field(default_factory=list[tuple[str, lqp.LQPNode]])

    def lookup(self, name: str) -> lqp.LQPNode | None:
        for entry_name, node in self.entries:
            if entry_name == name:
                return node
        return None


@dataclass
class InputFrame:
    """The fields of the element that a projection, a value projection, a
    filter or a function argument such as `group`'s `by:` or `into:` is
    applied to, as names. It binds no name; a `BoundNameFrame` above it
    binds the element. A field resolves to a `FieldAccessNode` over
    `input_lqp`, made on its first read and kept in `field_accesses`, so
    every read of a field through this frame shares one. A `*` expands these
    fields.

    Its context is the input's rows, or fewer of them (a donor's), and then
    each field is a list of the input's elements in that row (`group`'s
    `into:`)."""

    input_lqp: lqp.LQPNode
    field_accesses: dict[str, lqp.FieldAccessNode] = field(
        default_factory=dict[str, lqp.FieldAccessNode]
    )

    def lookup(self, name: str) -> lqp.LQPNode | None:
        return self.field_access(name)

    def field_access(self, name: str) -> lqp.FieldAccessNode | None:
        """The access of the element's field `name`, with the field's effective
        type (the input's cardinality followed by the field's), or None."""
        if name in self.field_accesses:
            return self.field_accesses[name]
        input_type = self.input_lqp.output_type
        match input_type:
            case NqlType(element=StructType() as input_struct) if input_struct.has_field(name):
                access = lqp.FieldAccessNode(
                    output_type=effective_field_type(
                        input_struct.get_field(name).field_type, input_type
                    ),
                    producer=self.input_lqp,
                    field_name=name,
                )
                self.field_accesses[name] = access
                return access
            case _:
                return None


@dataclass
class BoundNameFrame:
    """The frame that binds a bound name, `it` or a binder's name, to a
    bound value, `input_lqp`, and contributes no other names
    (docs/scope.md). A projection, a value projection, a filter and a
    function argument push one over their element, above its input frame;
    a pipe `x | e` pushes one over `x` as a whole for `e`."""

    input_lqp: lqp.LQPNode
    bound_name: str = ast.IT

    def lookup(self, name: str) -> lqp.LQPNode | None:
        if name == self.bound_name:
            return self.input_lqp
        return None


@dataclass
class SchemaFrame:
    """Root frame backed by a SchemaCatalog. Sits at the bottom of the initial
    scope and is checked last, so local bindings always shadow catalog names.
    A catalog name resolves to a `ScanNode`, a fresh one per lookup."""

    _catalog: SchemaCatalog

    def lookup(self, name: str) -> lqp.LQPNode | None:
        if name in self._catalog:
            return lqp.ScanNode(output_type=self._catalog.get_type(name), key=name)
        return None


@dataclass(frozen=True, kw_only=True)
class DotSourceFrame:
    """The frame a dot's body is built under (`ast.Dot`): it holds the dot's
    source, `source`, for the step its body starts with, the field access,
    struct projection or value projection applied to each element of it. It
    gives no names, so a step sees only the names of the element it is
    applied to, which its own input frame gives (docs/scope.md). Its context
    has one row per immediate element of `source`.

    `span` is the source's text, and `root_context` the length of the
    context of the chain of dots the dot is in: projections and filters in
    the chain check their input there for optional values they do not
    support yet."""

    source: lqp.LQPNode
    span: Span
    root_context: int

    def lookup(self, name: str) -> lqp.LQPNode | None:
        return None


type Frame = OutputFrame | InputFrame | BoundNameFrame | SchemaFrame | DotSourceFrame


@dataclass(frozen=True)
class Scope:
    """The frames in scope at a point of the query, in the order they were
    pushed, each paired with its context (docs/scope.md). The context of the
    last frame pushed is the context `K` of what is built there. A scope is not changed:
    pushing frames gives a new one, though an output frame grows in place as
    its struct's fields are built."""

    records: tuple[tuple[Context, Frame], ...]

    @staticmethod
    def root(catalog: SchemaCatalog) -> Scope:
        """The scope a query starts in: the catalog's tables, in the context
        `()`."""
        return Scope(((Context(None), SchemaFrame(catalog)),))

    @property
    def context(self) -> Context:
        """The context `K` of what is built in this scope."""
        return self.records[-1][0]

    def enter(self, context: Context, *frames: Frame) -> Scope:
        """This scope with `frames` pushed in a new context: what is built
        under them is built once per row of `context`. A projection, a value
        projection, a filter and a function argument enter their element's
        frames."""
        for frame in frames:
            match frame:
                case InputFrame(input_lqp=input_lqp):
                    assert same_cardinality(
                        input_lqp.output_type.cardinality[: len(context.cardinality)],
                        context.cardinality,
                    ), "an input frame's input must start with its context"
                case _:
                    pass
        return Scope((*self.records, *((context, frame) for frame in frames)))

    def push(self, *frames: Frame) -> Scope:
        """This scope with `frames` pushed in the same context."""
        return self.enter(self.context, *frames)


def resolve(scope: Scope, name: str) -> tuple[lqp.LQPNode, Cardinality] | None:
    """Resolve `name` in `scope` (docs/scope.md).

    Walks the frames innermost → outermost and takes the first frame whose
    `lookup` finds the name. A `BoundNameFrame` sits above the input frame of its
    element, so a bound name is found before the element's fields, a nested
    step reaches an enclosing element by its binder's name, and a name of
    an inner frame hides it.

    `it` is the exception: it names the bound value of the innermost
    `BoundNameFrame` only, and nothing when that frame's bound name is written
    (`innermost_bound_name` tells which).

    Returns the LQP node the name resolves to and the context of the frame
    it resolved in: the rows the name is paired with."""
    for context, frame in reversed(scope.records):
        if name == ast.IT:
            # `it` names the bound value of the innermost `BoundNameFrame` only.
            match frame:
                case BoundNameFrame(bound_name=ast.IT):
                    return frame.input_lqp, context.cardinality
                case BoundNameFrame():
                    return None
                case _:
                    continue
        match frame.lookup(name):
            case None:
                continue
            case result:
                return result, context.cardinality
    return None


def bound_name(binder: ast.Binder | None) -> str:
    """The name a `BoundNameFrame` binds: the binder's, or `it` without one."""
    return ast.IT if binder is None else binder.name


def innermost_bound_name(scope: Scope) -> str | None:
    """The bound name of the innermost `BoundNameFrame`: what `it` would have to be
    to resolve there. None outside any such frame."""
    for _, frame in reversed(scope.records):
        if isinstance(frame, BoundNameFrame):
            return frame.bound_name
    return None
