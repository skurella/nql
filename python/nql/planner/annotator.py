from typing import assert_never

from nql.errors import AnnotationError
from nql.planner.ast import Expression, FieldAccess, Literal, StructLiteral
from nql.types import BoolType, FieldDef, FloatType, IntType, StructType, TextType


def annotate(node: Expression) -> None:
    """Annotate a parsed AST in place. Raises AnnotationError on failure."""
    match node:
        case Literal():
            _annotate_literal(node)
        case StructLiteral():
            _annotate_struct_literal(node)
        case FieldAccess():
            _annotate_field_access(node)
        case _:
            assert_never(node)


def _annotate_literal(node: Literal) -> None:
    # bool must be checked before int: bool is a subclass of int in Python
    match node.value:
        case bool():
            node.output_type = BoolType()
        case int():
            node.output_type = IntType()
        case float():
            node.output_type = FloatType()
        case str():
            node.output_type = TextType()
        case _ as unreachable:
            raise AnnotationError(f"unexpected literal type: {type(unreachable)}", node.span)


def _annotate_field_access(node: FieldAccess) -> None:
    annotate(node.obj)
    obj_type = node.obj.output_type
    if not isinstance(obj_type, StructType):
        raise AnnotationError("cannot access field on non-struct type", node.span)
    if not obj_type.has_field(node.name):
        raise AnnotationError(f"no field {node.name!r}", node.span)
    node.output_type = obj_type.get_field(node.name).field_type


def _annotate_struct_literal(node: StructLiteral) -> None:
    seen: set[str] = set()
    out_fields: list[FieldDef] = []
    for f in node.fields:
        if f.name in seen:
            raise AnnotationError(f"duplicate field {f.name!r}", f.span)
        seen.add(f.name)
        annotate(f.value)
        assert f.value.output_type is not None
        out_fields.append(FieldDef(name=f.name, field_type=f.value.output_type))
    node.output_type = StructType(fields=tuple(out_fields))
