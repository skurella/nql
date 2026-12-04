from __future__ import annotations

from dataclasses import dataclass, field

from nql.catalog import SchemaCatalog
from nql.planner import ast, lqp
from nql.types import NqlType, StructType, effective_field_type
from nql.types.cardinality import Cardinality, same_cardinality


@dataclass(frozen=True)
class Context:
    """The enclosing context `K` of an expression: it is built once per row
    of `K` (docs/scope.md). The LQP builder passes it down beside the scope;
    the scope gives names only.

    `input` is a node with one value per row of `K`, or None at the top
    level, where `K` is `()`. A name or literal lifted to the context is
    lifted to it, and a struct's projection takes it as its input. It is the
    input of the innermost projection, value projection, filter or `group`
    argument, or the donor that gives that input's rows."""

    input: lqp.LQPNode | None

    @property
    def cardinality(self) -> Cardinality:
        """`K`: the cardinality of `input`, `()` at the top level."""
        return () if self.input is None else self.input.output_type.cardinality


@dataclass
class StructFrame:
    """The growing output frame of a struct: a struct literal's, a
    projection's or a function argument's. Each entry maps a name to the LQP
    node built for it. `context` is the context the struct is built in, which
    its fields are paired with."""

    context: Context
    entries: list[tuple[str, lqp.LQPNode]] = field(default_factory=list[tuple[str, lqp.LQPNode]])

    def lookup(self, name: str) -> lqp.LQPNode | None:
        for entry_name, node in self.entries:
            if entry_name == name:
                return node
        return None


@dataclass
class FieldsFrame:
    """The fields of the element that a projection, a value projection, a
    filter or a function argument such as `group`'s `by:` or `into:` is
    applied to, as names. It binds no name; a `BoundNameFrame` above it
    binds the element. A field resolves to a `FieldAccessNode` over
    `input_lqp`, made on its first read and kept in `field_accesses`, so
    every read of a field through this frame shares one. A `*` expands these
    fields.

    `context` is the context the body inside the frame is built in, which
    the fields are paired with: the input's cardinality, or a prefix of it
    (a donor's rows), and then each field is a list of the input's elements
    in that row (`group`'s `into:`)."""

    input_lqp: lqp.LQPNode
    context: Context
    field_accesses: dict[str, lqp.FieldAccessNode] = field(
        default_factory=dict[str, lqp.FieldAccessNode]
    )

    def __post_init__(self) -> None:
        rows = self.context.cardinality
        assert same_cardinality(self.input_lqp.output_type.cardinality[: len(rows)], rows), (
            "a fields frame's input must start with its context"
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
    function argument push one over their element, above its fields frame;
    a pipe `x | e` pushes one over `x` as a whole for `e`; a struct literal
    pushes one over `{}`. `context` is the context the bound value is paired
    with: the body's, which for an element is its fields frame's."""

    input_lqp: lqp.LQPNode
    context: Context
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
    # Catalog tables are at the top level.
    context: Context = Context(None)

    def lookup(self, name: str) -> lqp.LQPNode | None:
        if name in self._catalog:
            return lqp.ScanNode(output_type=self._catalog.get_type(name), key=name)
        return None


type Frame = StructFrame | FieldsFrame | BoundNameFrame | SchemaFrame
type Scope = list[Frame]


def resolve(scope: Scope, name: str) -> tuple[lqp.LQPNode, Cardinality] | None:
    """Resolve `name` in `scope` (docs/scope.md).

    Walks the frames innermost → outermost and takes the first frame whose
    `lookup` finds the name. A `BoundNameFrame` sits above the fields frame of its
    element, so a bound name is found before the element's fields, a nested
    step reaches an enclosing element by its binder's name, and a name of
    an inner frame hides it.

    `it` is the exception: it names the bound value of the innermost
    `BoundNameFrame` only, and nothing when that frame's bound name is written
    (`innermost_bound_name` tells which).

    Returns the LQP node the name resolves to and the context of the frame
    it resolved in: the rows the name is paired with."""
    for frame in reversed(scope):
        if name == ast.IT:
            # `it` names the bound value of the innermost `BoundNameFrame` only.
            match frame:
                case BoundNameFrame(bound_name=ast.IT):
                    return frame.input_lqp, frame.context.cardinality
                case BoundNameFrame():
                    return None
                case _:
                    continue
        match frame.lookup(name):
            case None:
                continue
            case result:
                return result, frame.context.cardinality
    return None


def bound_name(binder: ast.Binder | None) -> str:
    """The name a `BoundNameFrame` binds: the binder's, or `it` without one."""
    return ast.IT if binder is None else binder.name


def innermost_bound_name(scope: Scope) -> str | None:
    """The bound name of the innermost `BoundNameFrame`: what `it` would have to be
    to resolve there. None outside any such frame."""
    for frame in reversed(scope):
        if isinstance(frame, BoundNameFrame):
            return frame.bound_name
    return None
