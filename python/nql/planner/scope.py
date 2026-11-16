from __future__ import annotations

from collections.abc import Iterator
from dataclasses import dataclass, field

from nql.catalog import SchemaCatalog
from nql.planner import ast
from nql.types import Cardinality, NqlType, StructType, effective_field_type


@dataclass
class SiblingResolution:
    """A name resolved to a sibling in the same struct or projection body.
    The bound LQP node is the producer's already-built LQP — no access
    wrapper needed."""

    producer: ast.Expression


@dataclass(frozen=True)
class InputResolution:
    """A name resolved through an input frame. Names a field of the input
    expression of a projection, value projection or bracket; the LQP
    builder lowers it to a FieldAccessNode wrapping the input. `field_type` is the field's
    *effective* type (the input's cardinality followed by the field's) — precomputed
    here so the builder doesn't need cardinality logic. It's excluded
    from equality/hashing because it's a derived function of
    `(input_expr, field_name)`; two InputResolutions for the same
    logical access dedupe to one cached FieldAccessNode."""

    input_expr: ast.Expression
    field_name: str
    field_type: NqlType = field(compare=False)


@dataclass(frozen=True)
class SchemaResolution:
    """A name resolved to a catalog entry. Carries the type directly so the
    annotator does not need to reach back into the catalog."""

    key: str
    nql_type: NqlType


@dataclass(frozen=True)
class BoundResolution:
    """A frame's bound name, resolved to the input expression of the frame
    that binds it: an input frame's current element or a pipe's left side
    (docs/scope.md). Its type is that expression's type. The only bound
    name today is `it`."""

    input_expr: ast.Expression


type Resolution = SiblingResolution | InputResolution | SchemaResolution | BoundResolution


@dataclass
class BodyFrame:
    """A frame contributed by a struct literal body or a projection's
    growing output. Each entry maps a name to a Resolution describing
    how the bound value was determined."""

    entries: list[tuple[str, Resolution]] = field(default_factory=list[tuple[str, Resolution]])

    def lookup(self, name: str) -> Resolution | None:
        for entry_name, resolution in self.entries:
            if entry_name == name:
                return resolution
        return None


@dataclass
class InputFrame:
    """A frame contributed by the input expression of a projection, a
    value projection, a bracket or `group`'s `by:`. It binds `bound_name` to
    the current element, and lookups of the element's fields through it
    produce InputResolution values pinned to the input expression so the
    LQP builder can wrap them in FieldAccessNodes.
    The full input type is held so resolutions can carry the field's
    effective type — the builder reads that and never touches cardinality."""

    input_expr: ast.Expression
    input_type: NqlType
    bound_name: str = ast.IT

    def lookup(self, name: str) -> Resolution | None:
        match self.input_type:
            case NqlType(element=StructType() as input_struct) if input_struct.has_field(name):
                return InputResolution(
                    input_expr=self.input_expr,
                    field_name=name,
                    field_type=effective_field_type(
                        input_struct.get_field(name).field_type, self.input_type.cardinality
                    ),
                )
            case _:
                return None


@dataclass
class PipeFrame:
    """The frame a pipe `x | e` pushes for `e`. It binds `bound_name` to `x`
    as a whole and contributes no other names (docs/scope.md)."""

    input_expr: ast.Expression
    bound_name: str = ast.IT

    def lookup(self, name: str) -> Resolution | None:
        return None


@dataclass
class SchemaFrame:
    """Root frame backed by a SchemaCatalog. Sits at the bottom of the initial
    scope and is checked last, so local bindings always shadow catalog names."""

    _catalog: SchemaCatalog

    def lookup(self, name: str) -> SchemaResolution | None:
        if name in self._catalog:
            return SchemaResolution(key=name, nql_type=self._catalog.get_type(name))
        return None


type Frame = BodyFrame | InputFrame | PipeFrame | SchemaFrame
type Scope = list[Frame]


def resolve(scope: Scope, name: str) -> tuple[Resolution, Cardinality] | None:
    """Walk frames innermost → outermost. An input or pipe frame binds its
    bound name. `it` is reserved: no other frame binds it, so it resolves
    only to the innermost frame whose bound name it is.

    Returns the resolution and the context of the frame it resolved in: the
    rows the name is paired with (docs/scope.md)."""
    for subscope in subscopes(scope):
        frame = subscope[-1]
        if isinstance(frame, InputFrame | PipeFrame) and name == frame.bound_name:
            return BoundResolution(input_expr=frame.input_expr), context_cardinality(subscope)
        if name == ast.IT:
            continue
        result = frame.lookup(name)
        if result is not None:
            return result, context_cardinality(subscope)
    return None


def subscopes(scope: Scope) -> Iterator[Scope]:
    """The scope, then the scope without its innermost frame, and so on:
    `[a, b, c]`, `[a, b]`, `[a]`. Each one's last frame sees the frames
    beneath it, so `context_cardinality` of a subscope is the context of its
    last frame."""
    for end in range(len(scope), 0, -1):
        yield scope[:end]


def context_cardinality(scope: Scope) -> Cardinality:
    """The enclosing context `K`: the cardinality of the innermost projection,
    value projection, bracket or `group` input frame, or `()` when no such
    frame encloses the current position. Only input frames introduce rows:
    a struct literal's body and a pipe's body take their enclosing context,
    and a projection's output has its input's rows."""
    for frame in reversed(scope):
        if isinstance(frame, InputFrame):
            return frame.input_type.cardinality
    return ()
