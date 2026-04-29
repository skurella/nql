from __future__ import annotations

from dataclasses import dataclass, field

from nql.catalog import SchemaCatalog
from nql.planner import ast
from nql.types import NqlType


@dataclass
class SiblingResolution:
    """A name resolved to a sibling in the same struct or projection body.
    The bound LQP node is the producer's already-built LQP — no access
    wrapper needed."""

    producer: ast.Expression


@dataclass
class InputResolution:
    """A name resolved through a projection's input frame. Names a field
    of the projection's input expression; the LQP builder lowers it to a
    FieldAccessNode wrapping the input."""

    input_expr: ast.Expression
    field_name: str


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
    expression so the LQP builder can wrap them in FieldAccessNodes."""

    input_expr: ast.Expression
    field_names: frozenset[str]

    def lookup(self, name: str) -> Resolution | None:
        if name in self.field_names:
            return InputResolution(input_expr=self.input_expr, field_name=name)
        return None

    def has(self, name: str) -> bool:
        return name in self.field_names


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
