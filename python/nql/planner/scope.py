from __future__ import annotations

from collections.abc import Iterator
from dataclasses import dataclass, field

from nql.catalog import SchemaCatalog
from nql.planner import ast, lqp
from nql.types import Cardinality, NqlType, StructType, effective_field_type


@dataclass
class BodyFrame:
    """A frame contributed by a struct literal body or a projection's
    growing output. Each entry maps a name to the LQP node built for it."""

    entries: list[tuple[str, lqp.LQPNode]] = field(default_factory=list[tuple[str, lqp.LQPNode]])

    def lookup(self, name: str) -> lqp.LQPNode | None:
        if name == ast.IT:
            # `it` is never a sibling, even when `*` copies a field named `it`.
            return None
        for entry_name, node in self.entries:
            if entry_name == name:
                return node
        return None


@dataclass
class InputFrame:
    """A frame contributed by the input of a projection, a value projection,
    a filter or a function argument such as `group`'s `by:` or `into:`. It
    binds `bound_name` to the current element, `input_lqp`, found before the
    element's fields. A field resolves to a `FieldAccessNode` over
    `input_lqp`, made on its first read and kept in `field_accesses`, so
    every read of a field through this frame shares one.

    Its rows, the context `K` of the body inside it, are the input's. Given
    a `donor`, a node whose cardinality the input's starts with, they are
    the donor's instead: the body is evaluated once per row of the donor,
    `bound_name` is the input's elements in that row, and each field is a
    list of theirs (`group`'s `into:`)."""

    input_lqp: lqp.LQPNode
    bound_name: str = ast.IT
    donor: lqp.LQPNode | None = None
    field_accesses: dict[str, lqp.FieldAccessNode] = field(
        default_factory=dict[str, lqp.FieldAccessNode]
    )

    def __post_init__(self) -> None:
        if self.donor is not None:
            donor_cardinality = self.donor.output_type.cardinality
            assert (
                self.input_lqp.output_type.cardinality[: len(donor_cardinality)]
                == donor_cardinality
            ), "an input frame's input must start with its donor's cardinality"

    @property
    def effective_donor(self) -> lqp.LQPNode:
        """The node whose rows this frame introduces: the donor, or without
        one the input."""
        return self.input_lqp if self.donor is None else self.donor

    def lookup(self, name: str) -> lqp.LQPNode | None:
        if name == self.bound_name:
            return self.input_lqp
        if name == ast.IT:
            # `it` is never a field: a binder with another name hides it.
            return None
        return self.field_access(name)

    def field_access(self, name: str) -> lqp.FieldAccessNode | None:
        """The access of the element's field `name`, with the field's effective
        type (the input's cardinality followed by the field's), or None; the
        bound name is not a field."""
        if name in self.field_accesses:
            return self.field_accesses[name]
        input_type = self.input_lqp.output_type
        match input_type:
            case NqlType(element=StructType() as input_struct) if input_struct.has_field(name):
                access = lqp.FieldAccessNode(
                    output_type=effective_field_type(
                        input_struct.get_field(name).field_type, input_type.cardinality
                    ),
                    producer=self.input_lqp,
                    field_name=name,
                )
                self.field_accesses[name] = access
                return access
            case _:
                return None


@dataclass
class PipeFrame:
    """The frame a pipe `x | e` pushes for `e`. It binds `bound_name` to `x`
    as a whole, `input_lqp`, and contributes no other names
    (docs/scope.md)."""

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
        if name == ast.IT:
            # `it` is never a catalog entry.
            return None
        if name in self._catalog:
            return lqp.ScanNode(output_type=self._catalog.get_type(name), key=name)
        return None


type Frame = BodyFrame | InputFrame | PipeFrame | SchemaFrame
type Scope = list[Frame]


def resolve(scope: Scope, name: str) -> tuple[lqp.LQPNode, Cardinality] | None:
    """Resolve `name` in `scope` (docs/scope.md).

    A written bound name (a binder's `c`) is looked up first, so a sibling,
    a field or a catalog entry named `c` never hides it; a nested step
    reaches an enclosing element by it. Any other name walks the frames
    innermost → outermost and takes the first frame whose `lookup` finds it.

    `it` is the exception: it names the bound value of the innermost input
    or pipe frame only, and nothing when that frame's bound name is written
    (`innermost_bound_name` tells which).

    Returns the LQP node the name resolves to and the context of the frame
    it resolved in: the rows the name is paired with."""
    # A binder's name first; `it` is not a written name, see the walk below.
    if name != ast.IT and (bound := resolve_bound_name(scope, name)) is not None:
        return bound
    for subscope in subscopes(scope):
        frame = subscope[-1]
        match frame.lookup(name):
            case None if name == ast.IT and isinstance(frame, InputFrame | PipeFrame):
                # Only the innermost input or pipe frame can bind `it`, and its
                # binder is named otherwise: `it` is not in scope.
                return None
            case None:
                continue
            case result:
                return result, context_cardinality(subscope)
    return None


def resolve_bound_name(scope: Scope, bound_name: str) -> tuple[lqp.LQPNode, Cardinality] | None:
    """The value of the innermost input or pipe frame binding the written
    name `bound_name` (a binder's, never `it`), and the frame's context, or
    None when no frame binds it."""
    assert bound_name != ast.IT, "`it` is resolved by `resolve` itself"
    for subscope in subscopes(scope):
        frame = subscope[-1]
        if isinstance(frame, InputFrame | PipeFrame) and frame.bound_name == bound_name:
            return frame.input_lqp, context_cardinality(subscope)
    return None


def bound_name(binder: ast.Binder | None) -> str:
    """The name an input or pipe frame binds: the binder's, or `it` without
    one."""
    return ast.IT if binder is None else binder.name


def innermost_bound_name(scope: Scope) -> str | None:
    """The bound name of the innermost input or pipe frame: what `it` would
    have to be to resolve there. None outside any such frame."""
    for frame in reversed(scope):
        if isinstance(frame, InputFrame | PipeFrame):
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
    a struct literal's body and a pipe's body take their enclosing context,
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
