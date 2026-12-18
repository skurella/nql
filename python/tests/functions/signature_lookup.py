"""Looks up the signature an operator declares for exactly some element
types, with no implicit conversion, and makes the call signature of a
declared one: for tests that build LQP nodes by hand or apply a signature
directly."""

from collections.abc import Callable

from nql.functions.default_catalog import SCALAR_FUNCTIONS
from nql.functions.kernels import ScalarCallSignature, ScalarOp
from nql.functions.signatures import (
    CallSignature,
    Parameter,
    PassedBy,
    Signature,
    SignatureChoice,
    choose_signature,
)
from nql.types.default_catalog import TYPE_CATALOG
from nql.types.element import ElementType, PrimitiveType
from nql.types.type import NqlType
from nql.values import Value


def positional(**elements: PrimitiveType) -> tuple[Parameter[PrimitiveType], ...]:
    """Parameters passed by position, each named by its keyword and of the
    element type it is given."""
    return tuple(
        Parameter(name=name, type=element, passed_by=PassedBy.POSITION, default=None, example=None)
        for name, element in elements.items()
    )


def declared_signature[Declarer, Apply](
    signatures: tuple[Signature[Declarer, Apply], ...], arguments: tuple[ElementType, ...]
) -> Signature[Declarer, Apply] | None:
    """The one of `signatures` whose parameters are exactly `arguments`, or
    None."""
    for signature in signatures:
        if signature.parameter_types == arguments:
            return signature
    return None


def declared_result(operator: ScalarOp, *elements: ElementType) -> PrimitiveType | None:
    """The result element type of the signature `operator` declares for
    exactly `elements`, or None."""
    signature = declared_signature(operator.signatures, elements)
    return None if signature is None else signature.result


def declared_apply(operator: ScalarOp, *elements: ElementType) -> Callable[..., Value]:
    """The implementation of the signature `operator` declares for exactly
    `elements`."""
    signature = declared_signature(operator.signatures, elements)
    assert signature is not None, f"{operator.name} declares no signature for {elements}"
    return signature.apply


def call_signature[Declarer, Apply](
    signatures: tuple[Signature[Declarer, Apply], ...], *arguments: NqlType
) -> CallSignature[Declarer, Apply]:
    """The call signature that a call of `arguments`, element types, gets
    through `choose_signature` among `signatures`, as the LQP builder chooses
    it."""
    match choose_signature(signatures, arguments, TYPE_CATALOG):
        case SignatureChoice(signature=chosen):
            return chosen
        case no_signature:
            raise AssertionError(f"{no_signature} for {arguments}")


def binary_signature(name: str, left: ElementType, right: ElementType) -> ScalarCallSignature:
    """The call signature of the operator `name` for operands of exactly
    `left` and `right`."""
    return call_signature(
        SCALAR_FUNCTIONS[name].signatures,
        NqlType(left, optional=False),
        NqlType(right, optional=False),
    )


def unary_signature(name: str, operand: ElementType) -> ScalarCallSignature:
    """The call signature of the operator `name` for an operand of exactly
    `operand`."""
    return call_signature(SCALAR_FUNCTIONS[name].signatures, NqlType(operand, optional=False))
