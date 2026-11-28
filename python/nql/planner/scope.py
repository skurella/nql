from __future__ import annotations

from collections.abc import Iterator
from dataclasses import dataclass, field

from nql.catalog import SchemaCatalog
from nql.planner import ast, lqp
from nql.types import DynamicType, NqlType, StructType, effective_field_type
from nql.types.cardinality import Cardinality, same_cardinality


@dataclass
class StructFrame:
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
    """A frame contributed by the input of a projection, a value projection,
    a filter or a function argument such as `group`'s `by:` or `into:`: the
    element's fields, and the rows of the body inside it. It binds no name;
    a `BoundNameFrame` above it binds the element. A field resolves to a
    `FieldAccessNode` over `input_lqp`, made on its first read and kept in
    `field_accesses`, so every read of a field through this frame shares
    one.

    Its rows, the context `K` of the body inside it, are the input's. Given
    a `donor`, a node whose cardinality the input's starts with, they are
    the donor's instead: the body is evaluated once per row of the donor,
    and each field is a list of the input's elements in that row (`group`'s
    `into:`)."""

    input_lqp: lqp.LQPNode
    donor: lqp.LQPNode | None = None
    field_accesses: dict[str, lqp.FieldAccessNode | lqp.DynamicFieldAccessNode] = field(
        default_factory=dict[str, lqp.FieldAccessNode | lqp.DynamicFieldAccessNode]
    )

    def __post_init__(self) -> None:
        if self.donor is not None:
            donor_cardinality = self.donor.output_type.cardinality
            assert same_cardinality(
                self.input_lqp.output_type.cardinality[: len(donor_cardinality)],
                donor_cardinality,
            ), "an input frame's input must start with its donor's cardinality"

    @property
    def effective_donor(self) -> lqp.LQPNode:
        """The node whose rows this frame introduces: the donor, or without
        one the input."""
        return self.input_lqp if self.donor is None else self.donor

    def lookup(self, name: str) -> lqp.LQPNode | None:
        return self.field_access(name)

    def field_access(self, name: str) -> lqp.FieldAccessNode | None:
        """The access of the element's field `name`, with the field's effective
        type (the input's cardinality followed by the field's), or None."""
        match self.field_accesses.get(name):
            case lqp.FieldAccessNode() as cached:
                return cached
            case _:
                pass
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

    def dynamic_field_access(self, name: str) -> lqp.DynamicFieldAccessNode | None:
        """The access of field `name` of a dynamic element, or None when the
        element is not dynamic. Any name is a field of a dynamic element; a
        name falls back to it only when no frame has it (`resolve`)."""
        match self.field_accesses.get(name):
            case lqp.DynamicFieldAccessNode() as cached:
                return cached
            case _:
                pass
        input_type = self.input_lqp.output_type
        if not isinstance(input_type.element, DynamicType):
            return None
        access = lqp.DynamicFieldAccessNode(
            output_type=NqlType(DynamicType(), input_type.cardinality, optional=True),
            producer=self.input_lqp,
            field_name=name,
        )
        self.field_accesses[name] = access
        return access


@dataclass
class BoundNameFrame:
    """The frame that binds a bound name, `it` or a binder's name, to a
    bound value, `input_lqp`, and contributes no other names and no rows
    (docs/scope.md). A projection, a value projection, a filter and a
    function argument push one over their element, above its input frame;
    a pipe `x | e` pushes one over `x` as a whole for `e`; a struct literal
    pushes one over `{}`."""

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


type Frame = StructFrame | InputFrame | BoundNameFrame | SchemaFrame
type Scope = list[Frame]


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
    for subscope in subscopes(scope):
        frame = subscope[-1]
        if name == ast.IT:
            # `it` names the bound value of the innermost `BoundNameFrame` only.
            match frame:
                case BoundNameFrame(bound_name=ast.IT):
                    return frame.input_lqp, context_cardinality(subscope)
                case BoundNameFrame():
                    return None
                case _:
                    continue
        match frame.lookup(name):
            case None:
                continue
            case result:
                return result, context_cardinality(subscope)
    # No frame has the name: it falls back to a field of the innermost
    # dynamic element (docs/2026-11-28 semi-structured.md).
    if name == ast.IT:
        return None
    for subscope in subscopes(scope):
        match subscope[-1]:
            case InputFrame() as frame:
                match frame.dynamic_field_access(name):
                    case None:
                        continue
                    case access:
                        return access, context_cardinality(subscope)
            case _:
                continue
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


def subscopes(scope: Scope) -> Iterator[Scope]:
    """The scope, then the scope without its innermost frame, and so on:
    `[a, b, c]`, `[a, b]`, `[a]`. Each one's last frame sees the frames
    beneath it, so `context_cardinality` of a subscope is the context of its
    last frame."""
    for end in range(len(scope), 0, -1):
        yield scope[:end]


def context_cardinality(scope: Scope) -> Cardinality:
    """The enclosing context `K`: the cardinality of the rows of the innermost
    projection, value projection, filter or `group` input frame (its donor's,
    when it has one), or `()` when no such
    frame encloses the current position. Only input frames introduce rows:
    a struct literal and a pipe's body take their enclosing context,
    and a projection's output has its input's rows."""
    for frame in reversed(scope):
        if isinstance(frame, InputFrame):
            return frame.effective_donor.output_type.cardinality
    return ()


def context_input(scope: Scope) -> lqp.LQPNode | None:
    """The input whose rows are the enclosing context `K`: that of the
    innermost input frame, or None outside any (`context_cardinality`)."""
    for frame in reversed(scope):
        if isinstance(frame, InputFrame):
            return frame.effective_donor
    return None
