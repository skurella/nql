from dataclasses import replace
from typing import assert_never

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError
from nql.exec.ops import AGGREGATE_OPS, BINARY_OPS, UNARY_OPS
from nql.planner import ast
from nql.planner.scope import (
    BodyFrame,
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
from nql.type_syntax import TypeValue, const_eval_type, scalar_type_value
from nql.types import (
    Alignment,
    BoolType,
    Cardinality,
    FieldDef,
    FloatType,
    IntType,
    NqlType,
    StructType,
    TextType,
    TypeType,
    lift_cardinality,
    lower_cardinality,
)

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
        # For each node that is a *type literal* — a bare scalar type name
        # (`int`), a `struct(...)` expression, or a postfix `[]` array type —
        # the constant `TypeValue` it evaluates to. The LQP builder lowers
        # these to a literal carrying the canonical type string.
        self.type_literals: dict[int, TypeValue] = {}

    def type_of(self, node: ast.Node) -> NqlType:
        return self.types[id(node)]

    def resolution_of(self, node: ast.Node) -> Resolution:
        return self.resolutions[id(node)]

    def star_expansion_of(self, node: ast.Star) -> StarExpansion:
        return self.star_expansions[id(node)]

    def group_by_keys_of(self, node: ast.GroupBy) -> tuple[str, ...]:
        return self.group_by_keys[id(node)]

    def type_literal_of(self, node: ast.Node) -> TypeValue | None:
        return self.type_literals.get(id(node))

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
            case ast.BinaryExpr():
                result = self._visit_binary_expr(node, scope)
            case ast.UnaryExpr():
                result = self._visit_unary_expr(node, scope)
            case ast.Filter():
                result = self._visit_filter(node, scope)
            case ast.GroupBy():
                result = self._visit_group_by(node, scope)
            case ast.Aggregate():
                result = self._visit_aggregate(node, scope, parent_cardinality)
            case ast.NameRef():
                result = self._visit_name_ref(node, scope)
            case ast.Projection():
                result = self._visit_projection(node, scope)
            case ast.StructTypeExpr() | ast.ArrayTypeExpr():
                result = self._visit_type_expr(node)
            case _:
                assert_never(node)
        self.types[id(node)] = result
        return result

    def _visit_type_expr(self, node: ast.StructTypeExpr | ast.ArrayTypeExpr) -> NqlType:
        # `struct(...)` / postfix `[]` are type literals: const-evaluate to a
        # TypeValue (which also validates well-formedness) and infer TypeType.
        # The builder reads the stored TypeValue to lower a runtime type value.
        self.type_literals[id(node)] = const_eval_type(node)
        return TypeType()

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
        if not isinstance(obj_type, StructType):
            raise AnnotationError("cannot access field on non-struct type", node.span)
        if not obj_type.has_field(node.name):
            raise AnnotationError(f"no field {node.name!r}", node.span)
        return lift_cardinality(obj_type.get_field(node.name).field_type, obj_type.cardinality)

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
        struct_items: list[tuple[ast.StructItem, NqlType]] = []
        seen: set[str] = set()
        for item in node.fields:
            if item.name in seen:
                raise AnnotationError(f"duplicate field {item.name!r}", item.span)
            seen.add(item.name)
            item_type = self.visit(item.expr, inner_scope, parent_cardinality)
            frame.entries.append((item.name, SiblingResolution(item.expr)))
            struct_items.append((item, item_type))

        out_fields: list[FieldDef] = []
        for item, item_type in struct_items:
            if parent_cardinality:
                item_type = self._lift_or_error(
                    item_type,
                    parent_cardinality,
                    f"field {item.name!r} has incompatible cardinality",
                    item.span,
                )
                item_type = lower_cardinality(item_type, parent_cardinality)
            out_fields.append(FieldDef(name=item.name, field_type=item_type))
        return StructType(fields=tuple(out_fields), cardinality=parent_cardinality)

    def _visit_name_ref(self, node: ast.NameRef, scope: Scope) -> NqlType:
        resolution = resolve(scope, node.name)
        if resolution is None:
            # An unbound name may still be a bare scalar type name (`int`)
            # used as a value. Scope wins first, so a local binding shadows it.
            type_value = scalar_type_value(node.name)
            if type_value is not None:
                self.type_literals[id(node)] = type_value
                return TypeType()
            raise AnnotationError(f"name {node.name!r} not in scope", node.span)
        self.resolutions[id(node)] = resolution
        match resolution:
            case SiblingResolution(producer=producer):
                return self.types[id(producer)]
            case InputResolution(field_type=field_type):
                return field_type
            case SchemaResolution(nql_type=nql_type):
                return nql_type

    def _visit_aggregate(
        self, node: ast.Aggregate, scope: Scope, parent_cardinality: Cardinality
    ) -> NqlType:
        operand_type = self.visit(node.operand, scope, parent_cardinality)
        operator = AGGREGATE_OPS[node.op]
        result = operator.resolve(operand_type)
        if result is None:
            raise AnnotationError(
                f"aggregate '{operator.name}' not supported for this type",
                node.span,
            )
        return result

    def _visit_filter(self, node: ast.Filter, scope: Scope) -> NqlType:
        input_type = self.visit(node.obj, scope)
        if not isinstance(input_type, StructType):
            raise AnnotationError("filter requires a struct", node.obj.span)
        input_cardinality = input_type.cardinality
        if not input_cardinality:
            raise AnnotationError("filter requires a non-singleton input", node.obj.span)

        input_frame = InputFrame(input_expr=node.obj, input_type=input_type)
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
        if not isinstance(lifted_predicate_type, BoolType):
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
            if isinstance(key_type, TypeType):
                raise AnnotationError(f"group key {key_name!r} cannot be a type value", node.span)
        return key_names

    def _visit_projection(self, node: ast.Projection, scope: Scope) -> NqlType:
        input_type = self.visit(node.obj, scope)
        if not isinstance(input_type, StructType):
            raise AnnotationError("projection requires a struct", node.span)
        input_frame = InputFrame(input_expr=node.obj, input_type=input_type)

        output_frame = BodyFrame()
        item_scope: Scope = [*scope, input_frame, output_frame]
        out_fields: list[FieldDef] = []
        seen: set[str] = set()

        for item in node.items:
            match item:
                case ast.Star():
                    expansion: list[InputResolution] = []
                    for field_def in input_type.fields:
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
                    out_fields.append(input_type.get_field(name))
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
