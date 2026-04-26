from typing import assert_never

from nql.errors import AnnotationError
from nql.exec.ops import BINARY_OPS, UNARY_OPS
from nql.planner import ast
from nql.planner.scope import (
    BodyFrame,
    InputFrame,
    InputResolution,
    Resolution,
    Scope,
    SiblingResolution,
    resolve,
)
from nql.types import BoolType, FieldDef, FloatType, IntType, NqlType, StructType, TextType

# A struct-typed expression's full set of fields, indexed by name.
type FieldProducerMap = dict[str, ast.Node]
# Names that a `*` projection item expands to, in input field order
# (skipping fields the projection has already emitted).
type StarExpansion = tuple[str, ...]


class Annotator:
    """Walks an AST, resolving names and inferring types. Resolutions are
    tagged: a sibling reference points at the producing AST node directly,
    while an input-frame reference records the input expression plus the
    field name so the LQP builder can wrap it in a FieldAccessNode."""

    def __init__(self) -> None:
        # Inferred output type per AST node.
        self.types: dict[int, NqlType] = {}
        # For each name reference (FieldRef and projection BareField),
        # the tagged Resolution. ast.FieldAccess (`.foo`) has no entry —
        # the LQP builder lowers it to a FieldAccessNode unconditionally.
        self.resolutions: dict[int, Resolution] = {}
        # For each `*`, the names it expands to, in input field order.
        # The LQP builder wraps each in a FieldAccessNode against the
        # projection's input.
        self.star_expansions: dict[int, StarExpansion] = {}
        # For each struct-typed expression, its field name → producer AST
        # node map. Used internally to type-check chained access (`a.b.c`)
        # and to enumerate a projection's input field names.
        self._field_producers: dict[int, FieldProducerMap] = {}

    def type_of(self, node: ast.Node) -> NqlType:
        return self.types[id(node)]

    def resolution_of(self, node: ast.Node) -> Resolution:
        return self.resolutions[id(node)]

    def star_expansion_of(self, node: ast.Star) -> StarExpansion:
        return self.star_expansions[id(node)]

    def visit(self, node: ast.Expression, scope: Scope) -> NqlType:
        match node:
            case ast.Literal():
                result = self._visit_literal(node)
            case ast.StructLiteral():
                result = self._visit_struct_literal(node, scope)
            case ast.FieldAccess():
                result = self._visit_field_access(node, scope)
            case ast.BinaryExpr():
                result = self._visit_binary_expr(node, scope)
            case ast.UnaryExpr():
                result = self._visit_unary_expr(node, scope)
            case ast.FieldRef():
                result = self._visit_field_ref(node, scope)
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
        if not isinstance(obj_type, StructType):
            raise AnnotationError("cannot access field on non-struct type", node.span)
        if not obj_type.has_field(node.name):
            raise AnnotationError(f"no field {node.name!r}", node.span)
        # Propagate field-producer info so chained access (`.a.b`) can
        # type-check `b` against `a`'s producer.
        producers = self._field_producers.get(id(node.obj))
        if producers is not None:
            self._inherit_producers(node, producers[node.name])
        return obj_type.get_field(node.name).field_type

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

    def _visit_struct_literal(self, node: ast.StructLiteral, scope: Scope) -> NqlType:
        frame = BodyFrame()
        inner_scope: Scope = [*scope, frame]
        out_fields: list[FieldDef] = []
        producers: FieldProducerMap = {}
        seen: set[str] = set()
        for field_literal in node.fields:
            if field_literal.name in seen:
                raise AnnotationError(f"duplicate field {field_literal.name!r}", field_literal.span)
            seen.add(field_literal.name)
            field_type = self.visit(field_literal.value, inner_scope)
            frame.entries.append((field_literal.name, SiblingResolution(field_literal.value)))
            producers[field_literal.name] = field_literal.value
            out_fields.append(FieldDef(name=field_literal.name, field_type=field_type))
        self._field_producers[id(node)] = producers
        return StructType(fields=tuple(out_fields))

    def _visit_field_ref(self, node: ast.FieldRef, scope: Scope) -> NqlType:
        resolution = resolve(scope, node.name)
        if resolution is None:
            raise AnnotationError(f"field {node.name!r} not in scope", node.span)
        self.resolutions[id(node)] = resolution
        producer = self._producer_for(resolution)
        self._inherit_producers(node, producer)
        return self.types[id(producer)]

    def _producer_for(self, resolution: Resolution) -> ast.Node:
        match resolution:
            case SiblingResolution(producer=producer):
                return producer
            case InputResolution(input_expr=input_expr, field_name=field_name):
                return self._field_producers[id(input_expr)][field_name]

    def _visit_projection(self, node: ast.Projection, scope: Scope) -> NqlType:
        input_type = self.visit(node.obj, scope)
        if not isinstance(input_type, StructType):
            raise AnnotationError("projection requires a struct", node.span)
        input_producers = self._field_producers[id(node.obj)]
        input_frame = InputFrame(input_expr=node.obj, field_names=frozenset(input_producers.keys()))

        output_frame = BodyFrame()
        item_scope: Scope = [*scope, input_frame, output_frame]
        out_fields: list[FieldDef] = []
        out_producers: FieldProducerMap = {}
        seen: set[str] = set()

        for item in node.items:
            match item:
                case ast.Star():
                    expansion: list[str] = []
                    for field_def in input_type.fields:
                        if field_def.name in seen:
                            continue
                        expansion.append(field_def.name)
                        out_fields.append(field_def)
                        seen.add(field_def.name)
                        # Sibling refs to a `*`-emitted name should also
                        # become FieldAccess on the input — the LQP node
                        # bound to the name is a FieldAccessNode.
                        output_frame.entries.append(
                            (
                                field_def.name,
                                InputResolution(input_expr=node.obj, field_name=field_def.name),
                            )
                        )
                        out_producers[field_def.name] = input_producers[field_def.name]
                    self.star_expansions[id(item)] = tuple(expansion)
                case ast.BareField(name=name):
                    if not input_frame.has(name):
                        raise AnnotationError(f"no field {name!r}", item.span)
                    if name in seen:
                        raise AnnotationError(f"duplicate output field {name!r}", item.span)
                    resolution = InputResolution(input_expr=node.obj, field_name=name)
                    self.resolutions[id(item)] = resolution
                    field_def = input_type.get_field(name)
                    out_fields.append(field_def)
                    seen.add(name)
                    output_frame.entries.append((name, resolution))
                    out_producers[name] = input_producers[name]
                case ast.ComputedField(name=name, expr=expr):
                    if name in seen:
                        raise AnnotationError(f"duplicate output field {name!r}", item.span)
                    expr_type = self.visit(expr, item_scope)
                    out_fields.append(FieldDef(name=name, field_type=expr_type))
                    seen.add(name)
                    output_frame.entries.append((name, SiblingResolution(expr)))
                    out_producers[name] = expr

        self._field_producers[id(node)] = out_producers
        return StructType(fields=tuple(out_fields))

    def _inherit_producers(self, node: ast.Node, producer: ast.Node) -> None:
        producers = self._field_producers.get(id(producer))
        if producers is not None:
            self._field_producers[id(node)] = producers
