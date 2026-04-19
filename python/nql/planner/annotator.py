from typing import assert_never

from nql.errors import AnnotationError
from nql.planner.ast import Expression, Literal
from nql.types import BoolType, FloatType, IntType, TextType


def annotate(node: Expression) -> None:
    """Annotate a parsed AST in place. Raises AnnotationError on failure."""
    match node:
        case Literal():
            _annotate_literal(node)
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
