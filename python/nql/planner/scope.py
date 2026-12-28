from __future__ import annotations

from dataclasses import dataclass, field
from itertools import groupby

from nql.catalog import SchemaCatalog
from nql.planner import ast, lqp
from nql.types.cardinality import Cardinality, same_cardinality
from nql.types.catalog import TypeCatalog
from nql.types.element import BOOL, TYPE, StructType
from nql.types.type import NqlType, cardinality_of, element_kind
from nql.values import TypeValue


@dataclass(frozen=True)
class Context:
    """The enclosing context `K` of an expression: it is built once per row
    of `K` (docs/language/enclosing-context.md). Each frame of a scope is paired with one: the
    context of what is built under the frame, which the frame's names are
    paired with.

    `input` is the node whose first `depth` axes are `K`: the input of the
    nearest dot's body, projection step, filter or `group` argument that
    encloses the expression in the query. It has more axes than `depth`
    when that input's elements are themselves lists. It is None outside
    all of them, where `K` is `()`. A name or literal lifted to the context
    is lifted to `input`'s first `depth` axes, and a projection step takes
    it as its input."""

    input: lqp.LQPNode | None
    depth: int

    @property
    def cardinality(self) -> Cardinality:
        """`K`: the first `depth` axes of `input`, or `()` without one."""
        if self.input is None:
            return ()
        return cardinality_of(self.input.output_type)[: self.depth]

    @property
    def present_input(self) -> lqp.LQPNode:
        """`input`, in a context that has one."""
        assert self.input is not None, "the context has no input"
        return self.input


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


@dataclass(frozen=True)
class InputField:
    """A name that resolves to field `field_name` of an input frame's element:
    the builder reads it from `producer`, the frame's input."""

    producer: lqp.LQPNode
    field_name: str


@dataclass
class InputFrame:
    """The fields of the element that a projection, a value projection, a
    filter or a function argument such as `group`'s `by:` or `into:` is
    applied to, as names. It binds no name; a `BoundNameFrame` above it
    binds the element. A field resolves to an `InputField` of `input_lqp`.

    Its context is the input's rows, or fewer of them, and then
    each field is a list of the input's elements in that row (`group`'s
    `into:`)."""

    input_lqp: lqp.LQPNode

    def lookup(self, name: str) -> InputField | None:
        match element_kind(self.input_lqp.output_type):
            case StructType() as input_struct if input_struct.has_field(name):
                return InputField(self.input_lqp, name)
            case _:
                return None


@dataclass
class BoundNameFrame:
    """The frame that binds a bound name, `it` or a binder's name, to a
    bound value, `input_lqp`, and contributes no other names
    (docs/implementation/scope.md). A projection, a value projection, a filter and a
    function argument push one over their element, above its input frame;
    a dot `x.body` pushes one over `x` alone, for `body`, whose first step
    resolves it; a pipe `x | e` pushes one over `x` as a whole for `e`."""

    input_lqp: lqp.LQPNode
    bound_name: str = ast.IT

    def lookup(self, name: str) -> lqp.LQPNode | None:
        if name == self.bound_name:
            return self.input_lqp
        return None


@dataclass
class CatalogFrame:
    """Root frame at the bottom of the initial scope, so local bindings
    shadow its names: the schema catalog's tables, then the names of the
    primitive types, `bool` and the type catalog's, so a table hides a type
    of its name. A table resolves to a `ScanNode` and a type name to a
    `LiteralNode` whose value is the type, a fresh one per lookup."""

    _catalog: SchemaCatalog
    _type_catalog: TypeCatalog

    def lookup(self, name: str) -> lqp.LQPNode | None:
        if name in self._catalog:
            return lqp.ScanNode(output_type=self._catalog.get_type(name), key=name)
        for primitive in (BOOL, *self._type_catalog.primitives):
            if primitive.name == name:
                return lqp.LiteralNode(
                    output_type=NqlType(TYPE, optional=False),
                    value=TypeValue(primitive, optional=False),
                )
        return None


type Frame = OutputFrame | InputFrame | BoundNameFrame | CatalogFrame


@dataclass(frozen=True)
class Scope:
    """The frames in scope at a point of the query, in the order they were
    pushed, each paired with its context (docs/implementation/scope.md). The context of the
    last frame pushed is the context `K` of what is built there. A scope is not changed:
    pushing frames gives a new one, though an output frame grows in place as
    its struct's fields are built."""

    records: tuple[tuple[Context, Frame], ...]

    @staticmethod
    def root(catalog: SchemaCatalog, type_catalog: TypeCatalog) -> Scope:
        """The scope a query starts in: the catalog's tables and the type
        names, in the context `()`."""
        return Scope(((Context(None, 0), CatalogFrame(catalog, type_catalog)),))

    @property
    def context(self) -> Context:
        """The context `K` of what is built in this scope."""
        return self.records[-1][0]

    @property
    def context_inputs(self) -> frozenset[lqp.LQPNode]:
        """The nodes that the rows of `K` are read from: the input of each
        context that adds an axis to `K`, and of its input frames, which
        differs from it in `group`'s `into:`."""
        inputs: set[lqp.LQPNode] = set()
        outer_depth = 0
        for context, records in groupby(self.records, key=lambda record: record[0]):
            adds_axis = context.depth > outer_depth
            outer_depth = context.depth
            if not adds_axis:
                continue
            if context.input is not None:
                inputs.add(context.input)
            for _, frame in records:
                match frame:
                    case InputFrame(input_lqp=input_lqp):
                        inputs.add(input_lqp)
                    case _:
                        pass
        return frozenset(inputs)

    def enter(self, context: Context, *frames: Frame) -> Scope:
        """This scope with `frames` pushed in a new context: what is built
        under them is built once per row of `context`. A projection, a value
        projection, a filter and a function argument enter their element's
        frames."""
        for frame in frames:
            match frame:
                case InputFrame(input_lqp=input_lqp):
                    assert same_cardinality(
                        cardinality_of(input_lqp.output_type)[: len(context.cardinality)],
                        context.cardinality,
                    ), "an input frame's input must start with its context"
                case _:
                    pass
        return Scope((*self.records, *((context, frame) for frame in frames)))

    def push(self, *frames: Frame) -> Scope:
        """This scope with `frames` pushed in the same context."""
        return self.enter(self.context, *frames)


def resolve(scope: Scope, name: str) -> tuple[lqp.LQPNode | InputField, Cardinality] | None:
    """Resolve `name` in `scope` (docs/language/names.md).

    Walks the frames innermost → outermost and takes the first frame whose
    `lookup` finds the name. A `BoundNameFrame` sits above the input frame of its
    element, so a bound name is found before the element's fields, a nested
    step reaches an enclosing element by its binder's name, and a name of
    an inner frame hides it.

    `it` is the exception: it names the bound value of the innermost
    `BoundNameFrame` only, and nothing when that frame's bound name is written
    (`innermost_bound_name` tells which).

    Returns what the name resolves to, an LQP node or a field of an input
    frame's element, and the context of the frame it resolved in: the rows
    the name is paired with."""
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


def innermost_bound_frame(scope: Scope) -> BoundNameFrame | None:
    """The innermost `BoundNameFrame`, or None outside any."""
    for _, frame in reversed(scope.records):
        match frame:
            case BoundNameFrame():
                return frame
            case _:
                continue
    return None


def innermost_bound_name(scope: Scope) -> str | None:
    """The bound name of the innermost `BoundNameFrame`: what `it` would have to be
    to resolve there. None outside any such frame."""
    frame = innermost_bound_frame(scope)
    return None if frame is None else frame.bound_name
