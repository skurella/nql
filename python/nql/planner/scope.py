from __future__ import annotations

from dataclasses import dataclass, field

from nql.catalog import SchemaCatalog
from nql.planner import ast
from nql.types import Cardinality, NqlType, StructType, lift_cardinality


@dataclass
class SiblingResolution:
    """A name resolved to a sibling in the same struct or projection body.
    The bound LQP node is the producer's already-built LQP — no access
    wrapper needed."""

    producer: ast.Expression


@dataclass(frozen=True)
class InputResolution:
    """A name resolved through a projection's input frame. Names a field
    of the projection's input expression; the LQP builder lowers it to a
    FieldAccessNode wrapping the input. `field_type` is the field's
    *effective* type (lifted by the input's cardinality) — precomputed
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


type Resolution = SiblingResolution | InputResolution | SchemaResolution


@dataclass(frozen=True)
class ItResolution:
    """`it` resolved to the innermost projection's or filter's input
    element (docs/scope.md). The builder lowers it to a direct edge into
    the input expression's built LQP; its type is the input's type."""

    input_expr: ast.Expression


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
    """A frame contributed by a projection's or filter's input expression.
    Lookups through it produce InputResolution values pinned to the input
    expression so the LQP builder can wrap them in FieldAccessNodes.
    The full input type is held so resolutions can carry the lifted
    field type — the builder reads that and never touches cardinality.
    A non-struct input has no fields, so it binds no names."""

    input_expr: ast.Expression
    input_type: NqlType

    def lookup(self, name: str) -> Resolution | None:
        if not isinstance(self.input_type, StructType) or not self.input_type.has_field(name):
            return None
        return InputResolution(
            input_expr=self.input_expr,
            field_name=name,
            field_type=lift_cardinality(
                self.input_type.get_field(name).field_type, self.input_type.cardinality
            ),
        )


@dataclass
class SchemaFrame:
    """Root frame backed by a SchemaCatalog. Sits at the bottom of the initial
    scope and is checked last, so local bindings always shadow catalog names."""

    _catalog: SchemaCatalog

    def lookup(self, name: str) -> SchemaResolution | None:
        if name in self._catalog:
            return SchemaResolution(key=name, nql_type=self._catalog.get_type(name))
        return None


type Frame = BodyFrame | InputFrame | SchemaFrame
type Scope = list[Frame]


def resolve(scope: Scope, name: str) -> Resolution | None:
    """Walk frames innermost → outermost."""
    for frame in reversed(scope):
        result = frame.lookup(name)
        if result is not None:
            return result
    return None


def resolve_it(scope: Scope) -> ItResolution | None:
    """`it` binds to the innermost input frame; body frames never bind it."""
    for frame in reversed(scope):
        if isinstance(frame, InputFrame):
            return ItResolution(input_expr=frame.input_expr)
    return None


def context_cardinality(scope: Scope) -> Cardinality:
    """The row cardinality of the innermost projection, filter or `group` input frame
    whose input has rows, or `()` when no such frame encloses the current
    position. Only input frames introduce rows: a struct literal's body
    takes its enclosing cardinality, a projection's output has its input's
    rows, and a projection over a single struct (`courses.{x: {l: lectures}.{...}}`)
    adds none, so the enclosing row stays the context."""
    for frame in reversed(scope):
        if isinstance(frame, InputFrame) and frame.input_type.cardinality:
            return frame.input_type.cardinality
    return ()
