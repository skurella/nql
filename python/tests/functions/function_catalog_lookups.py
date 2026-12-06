"""Looks up operators and aggregates in `FUNCTION_CATALOG` and the signatures
they declare, for the tests of the default function catalog and of the
language's functions."""

from nql.functions.declarations import AggregateFunction
from nql.functions.default_catalog import FUNCTION_CATALOG
from nql.functions.kernels import AggregateSignature, BinaryApply, BinaryOp, UnaryApply, UnaryOp
from nql.types.default_catalog import TYPE_CATALOG
from nql.types.element import ElementType, PrimitiveType
from nql.types.type import NqlType
from nql.values import Value
from tests.declared_signatures import declared_signature


def operator_result(operator: BinaryOp | UnaryOp, *elements: ElementType) -> PrimitiveType | None:
    """The result element type of the signature declared for `elements`, or
    None."""
    signature = declared_signature(operator.signatures, elements)
    return None if signature is None else signature.result


def binary_apply(name: str, left: ElementType, right: ElementType) -> BinaryApply:
    signature = declared_signature(FUNCTION_CATALOG.binary_operator(name).signatures, (left, right))
    assert signature is not None
    return signature.apply


def unary_apply(name: str, operand: ElementType) -> UnaryApply:
    signature = declared_signature(FUNCTION_CATALOG.unary_operator(name).signatures, (operand,))
    assert signature is not None
    return signature.apply


def aggregate(name: str) -> AggregateFunction:
    """The aggregate called `name` in `FUNCTION_CATALOG`."""
    function = FUNCTION_CATALOG.function(name)
    assert isinstance(function, AggregateFunction)
    return function


def one(element: ElementType, *, optional: bool = False) -> NqlType:
    """The type of one element that is a single value."""
    return NqlType(element, optional=optional)


def aggregate_result(op_name: str, element: NqlType) -> NqlType | str:
    """The result type of `op_name`'s signature for `element`, or why
    there is none."""
    match aggregate(op_name).signature_for(element, TYPE_CATALOG):
        case AggregateSignature(result=result):
            return result
        case str(message):
            return message


def apply_aggregate(op_name: str, element: ElementType, values: list[Value]) -> Value:
    """`op_name` applied to `values`, through the signature it declares for
    `element`."""
    match aggregate(op_name).signature_for(one(element), TYPE_CATALOG):
        case AggregateSignature(apply=apply):
            return apply(values)
        case str(message):
            raise AssertionError(message)
