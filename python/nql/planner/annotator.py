from dataclasses import replace
from typing import assert_never

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError
from nql.exec.ops import BINARY_OPS, UNARY_OPS
from nql.planner import ast
from nql.planner.scope import (
    BodyFrame,
    DynFrame,
    InputFrame,
    InputResolution,
    Resolution,
    SchemaFrame,
    SchemaResolution,
    Scope,
    SiblingResolution,
    resolve,
)
from nql.span import Span
from nql.types import (
    Alignment,
    BoolType,
    Cardinality,
    DynType,
    FieldDef,
    FloatType,
    IntType,
    NqlType,
    StructType,
    TextType,
    lift_cardinality,
    lower_cardinality,
)

type _ScalarBuilder = type[IntType | FloatType | TextType | BoolType | DynType]
_SCALAR_TYPE_BUILDERS: dict[str, _ScalarBuilder] = {
    "int": IntType,
    "float": FloatType,
    "text": TextType,
    "bool": BoolType,
    "dyn": DynType,
}


def _resolve_type_expr(expr: ast.TypeExpr, available: tuple[Alignment, ...]) -> NqlType:
    """Lower a TypeExpr to an NqlType. `available` is the operand's outer
    cardinality, consumed left-to-right by enclosing `[]` in the cast
    type — so casting a `dyn @ (E,)` value to `[{...}]` produces a typed
    table at `(E,)` rather than introducing a phantom inner axis.

    - **Scalar** (`int`, `text`, `dyn`, ...) — claims all of `available`
      as its cardinality.
    - **Struct** `{name: T, ...}` — claims all of `available` as its own
      cardinality; each field's type is resolved at empty `available`,
      matching how StructType.fields stores types relative to their
      parent struct.
    - **Array** `[T]` — consumes ONE axis from `available` (the
      outermost), or mints a fresh `Alignment` if none remain. The
      element T is resolved with the rest of `available`; the consumed
      axis is then prepended to the element type's cardinality.

    Worked examples (operand cardinality shown in parens):
      blob (())    `::int`                 -> IntType
      blob (())    `::[int]`               -> IntType @ (F,)
      events ((E,))`::{x: text}`           -> StructType{x: text} @ (E,)
      events ((E,))`::[{x: text}]`         -> StructType{x: text} @ (E,)
      events ((E,))`::[[int]]`             -> IntType @ (E, F)
      blob (())    `::{xs: [int]}`         -> Struct{xs: IntType @ (F,)}

    Raises AnnotationError on unknown scalar names or duplicate fields.
    """
    match expr:
        case ast.ScalarTypeExpr(name=name):
            builder = _SCALAR_TYPE_BUILDERS.get(name)
            if builder is None:
                raise AnnotationError(f"unknown cast target {name!r}", expr.span)
            return builder(cardinality=available)
        case ast.StructTypeExpr(fields=fields):
            seen: set[str] = set()
            field_defs: list[FieldDef] = []
            for field_expr in fields:
                if field_expr.name in seen:
                    raise AnnotationError(f"duplicate field {field_expr.name!r}", field_expr.span)
                seen.add(field_expr.name)
                # Field types in StructType.fields are stored relative to
                # the struct, so resolve them at empty `available`.
                field_type = _resolve_type_expr(field_expr.type_expr, ())
                field_defs.append(FieldDef(name=field_expr.name, field_type=field_type))
            return StructType(fields=tuple(field_defs), cardinality=available)
        case ast.ArrayTypeExpr(element=element):
            if available:
                consumed = available[0]
                rest = available[1:]
            else:
                consumed = Alignment()
                rest = ()
            inner = _resolve_type_expr(element, rest)
            return replace(inner, cardinality=(consumed, *inner.cardinality))
        case _ as unreachable:
            assert_never(unreachable)


# InputResolutions for the names a `*` expands to, in input field order
# (skipping fields the projection has already emitted). Each carries the
# field's effective type so the LQP builder can lower without re-doing
# cardinality work.
type StarExpansion = tuple[InputResolution, ...]


class Annotator:
    """Walks an AST, resolving names and inferring types. Resolutions are
    tagged: a sibling reference points at the producing AST node directly,
    while an input-frame reference records the input expression plus the
    field name so the LQP builder can wrap it in a FieldAccessNode."""

    def __init__(self, catalog: SchemaCatalog) -> None:
        self._catalog = catalog

        # Inferred output type per AST node.
        self.types: dict[int, NqlType] = {}
        # For each name reference (NameRef and projection BareField),
        # the tagged Resolution. ast.FieldAccess (`.foo`) has no entry —
        # the LQP builder lowers it to a FieldAccessNode unconditionally.
        # group_by BareField keys are not recorded here; their resolved
        # field names are captured in `group_by_keys`.
        self.resolutions: dict[int, Resolution] = {}
        # For each projection `*`, the names it expands to, in input field
        # order. The LQP builder wraps each in a FieldAccessNode against
        # the projection's input.
        self.star_expansions: dict[int, StarExpansion] = {}
        # For each `group_by`, the resolved input field names in grouping order.
        self.group_by_keys: dict[int, tuple[str, ...]] = {}

    def type_of(self, node: ast.Node) -> NqlType:
        return self.types[id(node)]

    def resolution_of(self, node: ast.Node) -> Resolution:
        return self.resolutions[id(node)]

    def star_expansion_of(self, node: ast.Star) -> StarExpansion:
        return self.star_expansions[id(node)]

    def group_by_keys_of(self, node: ast.GroupBy) -> tuple[str, ...]:
        return self.group_by_keys[id(node)]

    def annotate(self, node: ast.Expression) -> NqlType:
        return self.visit(node, [SchemaFrame(self._catalog)])

    def visit(
        self, node: ast.Expression, scope: Scope, parent_cardinality: Cardinality = ()
    ) -> NqlType:
        match node:
            case ast.Literal():
                result = self._visit_literal(node)
            case ast.StructLiteral():
                result = self._visit_struct_literal(node, scope, parent_cardinality)
            case ast.FieldAccess():
                result = self._visit_field_access(node, scope)
            case ast.Cast():
                result = self._visit_cast(node, scope)
            case ast.BinaryExpr():
                result = self._visit_binary_expr(node, scope)
            case ast.UnaryExpr():
                result = self._visit_unary_expr(node, scope)
            case ast.Filter():
                result = self._visit_filter(node, scope)
            case ast.GroupBy():
                result = self._visit_group_by(node, scope)
            case ast.NameRef():
                result = self._visit_name_ref(node, scope)
            case ast.Projection():
                result = self._visit_projection(node, scope)
            case _:
                assert_never(node)
        self.types[id(node)] = result
        return result

    def _visit_literal(self, node: ast.Literal) -> NqlType:
        match node.value:
            case bool():
                return BoolType()
            case int():
                return IntType()
            case float():
                return FloatType()
            case str():
                return TextType()
            case _ as unreachable:
                raise AnnotationError(f"unexpected literal type: {type(unreachable)}", node.span)

    def _visit_field_access(self, node: ast.FieldAccess, scope: Scope) -> NqlType:
        obj_type = self.visit(node.obj, scope)
        if isinstance(obj_type, DynType):
            # Walking through dyn produces dyn — the runtime checks
            # whether the field actually exists.
            return DynType(cardinality=obj_type.cardinality)
        if not isinstance(obj_type, StructType):
            raise AnnotationError("cannot access field on non-struct type", node.span)
        if not obj_type.has_field(node.name):
            raise AnnotationError(f"no field {node.name!r}", node.span)
        return lift_cardinality(obj_type.get_field(node.name).field_type, obj_type.cardinality)

    def _visit_cast(self, node: ast.Cast, scope: Scope) -> NqlType:
        operand_type = self.visit(node.operand, scope)
        target = _resolve_type_expr(node.target, operand_type.cardinality)
        if isinstance(operand_type, DynType):
            # Dyn → typed: the executor will assert the runtime shape
            # matches `target` at every leaf.
            return target
        if isinstance(target, DynType):
            # Typed → dyn: lossy widen, no runtime work.
            return target
        if isinstance(operand_type, StructType):
            raise AnnotationError("cast from struct not supported", node.span)
        if type(operand_type) is type(target) and operand_type.cardinality == target.cardinality:
            # Same scalar kind — accept as a no-op so users can write
            # explicit casts for documentation.
            return target
        raise AnnotationError(
            f"cast from {type(operand_type).__name__} not supported",
            node.span,
        )

    def _visit_binary_expr(self, node: ast.BinaryExpr, scope: Scope) -> NqlType:
        left_type = self.visit(node.left, scope)
        right_type = self.visit(node.right, scope)
        operator = BINARY_OPS.get(node.op)
        assert operator is not None
        result = operator.resolve(left_type, right_type)
        if result is None:
            raise AnnotationError(f"operator '{node.op}' not supported for these types", node.span)
        return result

    def _visit_unary_expr(self, node: ast.UnaryExpr, scope: Scope) -> NqlType:
        operand_type = self.visit(node.operand, scope)
        operator = UNARY_OPS.get(node.op)
        assert operator is not None
        result = operator.resolve(operand_type)
        if result is None:
            raise AnnotationError(f"unary '{node.op}' not supported for this type", node.span)
        return result

    def _visit_struct_literal(
        self, node: ast.StructLiteral, scope: Scope, parent_cardinality: Cardinality
    ) -> NqlType:
        """
        A struct literal inherits its parent cardinality: projection bodies pass the projection
        input K, while top-level and non-projection contexts pass ().

        Field types are visited in effective form, then fitted into K before being stored
        relative to K:

        - field `name: text @ K` stores as `text @ ()`
        - field `tag: int @ ()` lifts to `int @ K`, then stores as `int @ ()`
        - nested field `orders: {...} @ (K, B)` stores as `{...} @ (B,)`
        - divergent field `returns: int @ (A, C)` in a struct at `(A, B)`
          lifts to `int @ (A, B, C)`, then stores as `int @ (C,)`
        """

        frame = BodyFrame()
        inner_scope: Scope = [*scope, frame]
        field_items: list[tuple[ast.FieldLiteral, NqlType]] = []
        seen: set[str] = set()
        for field_literal in node.fields:
            if field_literal.name in seen:
                raise AnnotationError(f"duplicate field {field_literal.name!r}", field_literal.span)
            seen.add(field_literal.name)
            field_type = self.visit(field_literal.value, inner_scope, parent_cardinality)
            frame.entries.append((field_literal.name, SiblingResolution(field_literal.value)))
            field_items.append((field_literal, field_type))

        out_fields: list[FieldDef] = []
        for field_literal, field_type in field_items:
            if parent_cardinality:
                field_type = self._lift_or_error(
                    field_type,
                    parent_cardinality,
                    f"field {field_literal.name!r} has incompatible cardinality",
                    field_literal.span,
                )
                field_type = lower_cardinality(field_type, parent_cardinality)
            out_fields.append(FieldDef(name=field_literal.name, field_type=field_type))
        return StructType(fields=tuple(out_fields), cardinality=parent_cardinality)

    def _visit_name_ref(self, node: ast.NameRef, scope: Scope) -> NqlType:
        resolution = resolve(scope, node.name)
        if resolution is None:
            raise AnnotationError(f"name {node.name!r} not in scope", node.span)
        self.resolutions[id(node)] = resolution
        match resolution:
            case SiblingResolution(producer=producer):
                return self.types[id(producer)]
            case InputResolution(field_type=field_type):
                return field_type
            case SchemaResolution(nql_type=nql_type):
                return nql_type

    def _visit_filter(self, node: ast.Filter, scope: Scope) -> NqlType:
        input_type = self.visit(node.obj, scope)
        input_frame: InputFrame | DynFrame
        if isinstance(input_type, DynType):
            input_frame = DynFrame(input_expr=node.obj, cardinality=input_type.cardinality)
        elif isinstance(input_type, StructType):
            input_frame = InputFrame(input_expr=node.obj, input_type=input_type)
        else:
            raise AnnotationError("filter requires a struct or dyn", node.obj.span)
        input_cardinality = input_type.cardinality
        if not input_cardinality:
            raise AnnotationError("filter requires a non-singleton input", node.obj.span)

        predicate_scope: Scope = [*scope, input_frame]
        predicate_type = self.visit(node.predicate, predicate_scope)
        lifted_predicate_type = self._lift_or_error(
            predicate_type,
            input_cardinality,
            "filter predicate has incompatible cardinality",
            node.predicate.span,
        )
        # The predicate must align exactly to the input. lift_cardinality will
        # extend cardinality with disjoint axes (e.g. predicate over an unrelated
        # table), so an explicit equality check is needed beyond _lift_or_error.
        if lifted_predicate_type.cardinality != input_cardinality:
            raise AnnotationError(
                "filter predicate has incompatible cardinality", node.predicate.span
            )
        if not isinstance(lifted_predicate_type, (BoolType, DynType)):
            raise AnnotationError("filter predicate must be bool", node.predicate.span)
        # Output cardinality contract is documented on lqp.FilterNode.
        return replace(input_type, cardinality=(*input_cardinality[:-1], Alignment()))

    def _visit_group_by(self, node: ast.GroupBy, scope: Scope) -> NqlType:
        input_type = self.visit(node.obj, scope)
        if not isinstance(input_type, StructType):
            raise AnnotationError("group_by requires a struct", node.span)
        input_cardinality = input_type.cardinality
        if not input_cardinality:
            raise AnnotationError("group_by requires a non-singleton input", node.span)

        key_names = self._resolve_group_by_keys(node, input_type)
        self.group_by_keys[id(node)] = tuple(key_names)

        output_cardinality = (*input_cardinality[:-1], Alignment())
        value_alignment = Alignment()
        key_name_set = set(key_names)
        value_type = StructType(
            fields=tuple(
                field_definition
                for field_definition in input_type.fields
                if field_definition.name not in key_name_set
            ),
            cardinality=(value_alignment,),
        )
        output_fields: list[FieldDef] = [
            FieldDef(name=key_name, field_type=input_type.get_field(key_name).field_type)
            for key_name in key_names
        ]
        output_fields.append(FieldDef(name="value", field_type=value_type))
        return StructType(fields=tuple(output_fields), cardinality=output_cardinality)

    def _resolve_group_by_keys(self, node: ast.GroupBy, input_type: StructType) -> list[str]:
        key_names: list[str] = []
        seen: set[str] = set()
        for key in node.keys:
            match key:
                case ast.Star():
                    for field_def in input_type.fields:
                        if field_def.name in seen:
                            continue
                        seen.add(field_def.name)
                        key_names.append(field_def.name)
                case ast.BareField(name=name):
                    if name in seen:
                        raise AnnotationError(f"duplicate group key {name!r}", key.span)
                    seen.add(name)
                    key_names.append(name)
                case _:
                    assert_never(key)

        for key_name in key_names:
            if key_name == "value":
                raise AnnotationError(
                    "group key 'value' conflicts with group value field", node.span
                )
            if not input_type.has_field(key_name):
                raise AnnotationError(f"no field {key_name!r}", node.span)
            key_type = input_type.get_field(key_name).field_type
            if key_type.cardinality:
                raise AnnotationError(f"group key {key_name!r} cannot be a nested value", node.span)
            if isinstance(key_type, StructType):
                raise AnnotationError(f"group key {key_name!r} cannot be a struct value", node.span)
        return key_names

    def _visit_projection(self, node: ast.Projection, scope: Scope) -> NqlType:
        input_type = self.visit(node.obj, scope)
        input_frame: InputFrame | DynFrame
        if isinstance(input_type, DynType):
            input_frame = DynFrame(input_expr=node.obj, cardinality=input_type.cardinality)
        elif isinstance(input_type, StructType):
            input_frame = InputFrame(input_expr=node.obj, input_type=input_type)
        else:
            raise AnnotationError("projection requires a struct or dyn", node.span)

        output_frame = BodyFrame()
        item_scope: Scope = [*scope, input_frame, output_frame]
        out_fields: list[FieldDef] = []
        seen: set[str] = set()

        for item in node.items:
            match item:
                case ast.Star():
                    if isinstance(input_frame, DynFrame):
                        # Without a known field set there's no meaningful
                        # expansion. The user has to spell the fields out
                        # or cast the input to a typed struct first.
                        raise AnnotationError(
                            "'*' not supported on dyn input — list fields explicitly", item.span
                        )
                    expansion: list[InputResolution] = []
                    for field_def in input_frame.input_type.fields:
                        if field_def.name in seen:
                            continue
                        resolution = input_frame.lookup(field_def.name)
                        assert isinstance(resolution, InputResolution)
                        expansion.append(resolution)
                        out_fields.append(field_def)
                        seen.add(field_def.name)
                        output_frame.entries.append((field_def.name, resolution))
                    self.star_expansions[id(item)] = tuple(expansion)
                case ast.BareField(name=name):
                    resolution = input_frame.lookup(name)
                    if resolution is None:
                        raise AnnotationError(f"no field {name!r}", item.span)
                    assert isinstance(resolution, InputResolution)
                    if name in seen:
                        raise AnnotationError(f"duplicate output field {name!r}", item.span)
                    self.resolutions[id(item)] = resolution
                    if isinstance(input_frame, DynFrame):
                        # Field type is dyn relative to the projection's
                        # cardinality — strip the cardinality the same
                        # way StructType does.
                        out_fields.append(FieldDef(name=name, field_type=DynType()))
                    else:
                        out_fields.append(input_frame.input_type.get_field(name))
                    seen.add(name)
                    output_frame.entries.append((name, resolution))
                case ast.ComputedField(name=name, expr=expr):
                    if name in seen:
                        raise AnnotationError(f"duplicate output field {name!r}", item.span)
                    expr_type = self.visit(expr, item_scope, input_type.cardinality)
                    lifted_type = self._lift_or_error(
                        expr_type,
                        input_type.cardinality,
                        f"binding {name!r} has incompatible cardinality",
                        item.span,
                    )
                    relative_type = lower_cardinality(lifted_type, input_type.cardinality)
                    out_fields.append(FieldDef(name=name, field_type=relative_type))
                    seen.add(name)
                    output_frame.entries.append((name, SiblingResolution(expr)))

        return StructType(fields=tuple(out_fields), cardinality=input_type.cardinality)

    @staticmethod
    def _lift_or_error(
        nql_type: NqlType, parent_cardinality: Cardinality, message: str, span: Span
    ) -> NqlType:
        try:
            return lift_cardinality(nql_type, parent_cardinality)
        except AssertionError as exc:
            if detail := str(exc):
                message = f"{message}: {detail}"
            raise AnnotationError(message, span) from None
