from __future__ import annotations

from dataclasses import dataclass, field

from nql.catalog import SchemaCatalog
from nql.planner import ast
from nql.types import Cardinality, DynType, NqlType, StructType, lift_cardinality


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
    """A frame contributed by a projection's input expression. Lookups
    through it produce InputResolution values pinned to the input
    expression so the LQP builder can wrap them in FieldAccessNodes.
    The full StructType is held so resolutions can carry the lifted
    field type — the builder reads that and never touches cardinality."""

    input_expr: ast.Expression
    input_type: StructType

    def lookup(self, name: str) -> Resolution | None:
        if not self.input_type.has_field(name):
            return None
        return InputResolution(
            input_expr=self.input_expr,
            field_name=name,
            field_type=lift_cardinality(
                self.input_type.get_field(name).field_type, self.input_type.cardinality
            ),
        )

    def has(self, name: str) -> bool:
        return self.input_type.has_field(name)


@dataclass
class DynFrame:
    """A frame contributed by a projection's dyn-typed input. Resolves any
    name to a dyn-typed InputResolution at the input's cardinality — the
    annotator can't know which names are valid, so the runtime check at
    field-access time is the only authority. Surrounding-scope names are
    therefore unreachable from inside a dyn projection body; the user
    must rebind via a sibling computed field if they need them."""

    input_expr: ast.Expression
    cardinality: Cardinality

    def lookup(self, name: str) -> InputResolution:
        return InputResolution(
            input_expr=self.input_expr,
            field_name=name,
            field_type=DynType(cardinality=self.cardinality),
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


type Frame = BodyFrame | InputFrame | DynFrame | SchemaFrame
type Scope = list[Frame]


def resolve(scope: Scope, name: str) -> Resolution | None:
    """Walk frames innermost → outermost."""
    for frame in reversed(scope):
        result = frame.lookup(name)
        if result is not None:
            return result
    return None
