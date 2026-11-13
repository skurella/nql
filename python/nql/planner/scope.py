from __future__ import annotations

from dataclasses import dataclass, field

from nql.catalog import SchemaCatalog
from nql.planner import ast
from nql.types import Cardinality, NqlType, StructType, fresh_axes, lift_cardinality


@dataclass
class SiblingResolution:
    """A name resolved to a sibling in the same struct or projection body.
    The bound LQP node is the producer's already-built LQP — no access
    wrapper needed."""

    producer: ast.Expression


@dataclass(frozen=True)
class InputResolution:
    """A name resolved through an input frame. Names a field of the input
    expression of a projection, value projection or filter; the LQP
    builder lowers it to a FieldAccessNode wrapping the input. `field_type` is the field's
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


@dataclass(frozen=True)
class ItResolution:
    """The reserved name `it`, resolved to its innermost binding
    (docs/scope.md). `input_type` is the bound input's type as its frame
    holds it: lifted to the enclosing row for an input frame."""

    input_expr: ast.Expression
    input_type: NqlType = field(compare=False)


type Resolution = SiblingResolution | InputResolution | SchemaResolution | ItResolution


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
    value projection or a filter. Lookups through it produce
    InputResolution values pinned to the input expression so the LQP
    builder can wrap them in FieldAccessNodes.
    `input_type` is the input's type lifted to the enclosing row, so
    resolutions carry the field type as the body sees it — the builder
    reads that and never touches cardinality."""

    input_expr: ast.Expression
    input_type: NqlType

    def lookup(self, name: str) -> Resolution | None:
        match self.input_type:
            case StructType() as struct_type if struct_type.has_field(name):
                return InputResolution(
                    input_expr=self.input_expr,
                    field_name=name,
                    field_type=lift_cardinality(
                        struct_type.get_field(name).field_type, struct_type.cardinality
                    ),
                )
            case _:
                return None


@dataclass
class PipeFrame:
    """The frame a pipe `x | e` pushes for `e`; it binds only `it` (docs/scope.md)."""

    input_expr: ast.Expression
    input_type: NqlType

    def lookup(self, name: str) -> Resolution | None:
        return None


@dataclass
class SchemaFrame:
    """Root frame backed by a SchemaCatalog. Sits at the bottom of the initial
    scope and is checked last, so local bindings always shadow catalog names.
    Each lookup gives the table fresh axes: every reference is the whole
    table, unrelated to the rows of any other reference (docs/scope.md)."""

    _catalog: SchemaCatalog

    def lookup(self, name: str) -> SchemaResolution | None:
        if name in self._catalog:
            return SchemaResolution(key=name, nql_type=fresh_axes(self._catalog.get_type(name)))
        return None


type Frame = BodyFrame | InputFrame | PipeFrame | SchemaFrame
type Scope = list[Frame]


def resolve(scope: Scope, name: str) -> Resolution | None:
    """Walk frames innermost → outermost. `it` binds only to the innermost
    input or pipe frame; no other frame can bind it, since it is a reserved word."""
    for frame in reversed(scope):
        if name == ast.IT:
            if isinstance(frame, InputFrame | PipeFrame):
                return ItResolution(input_expr=frame.input_expr, input_type=frame.input_type)
            continue
        result = frame.lookup(name)
        if result is not None:
            return result
    return None


def context_cardinality(scope: Scope) -> Cardinality:
    """The row cardinality of the innermost projection, value projection,
    filter or `group` input frame, or `()` when no such frame encloses the
    current position. Only input frames introduce rows: a struct literal's
    body takes its enclosing cardinality, and a projection's output has its
    input's rows. An input is lifted to the enclosing row (docs/scope.md),
    so the innermost input frame holds every enclosing row."""
    for frame in reversed(scope):
        if isinstance(frame, InputFrame):
            return frame.input_type.cardinality
    return ()
