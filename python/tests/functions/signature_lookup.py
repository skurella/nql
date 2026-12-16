"""Looks up the signature an operator declares for exactly some element
types, with no implicit conversion: for tests that build LQP nodes by hand
or apply a signature directly."""

from collections.abc import Callable

from nql.functions.declarations import DeclaredScalarFunction, ScalarFunction
from nql.functions.default_catalog import SCALAR_FUNCTIONS
from nql.functions.kernels import ScalarApply, ScalarSignature
from nql.functions.signatures import Signature
from nql.types.default_catalog import TYPE_CATALOG
from nql.types.element import ElementType, PrimitiveType
from nql.types.type import NqlType
from nql.values import Value


def declared_signature[Apply](
    signatures: tuple[Signature[Apply], ...], arguments: tuple[ElementType, ...]
) -> Signature[Apply] | None:
    """The one of `signatures` whose parameters are exactly `arguments`, or
    None."""
    for signature in signatures:
        if signature.parameters == arguments:
            return signature
    return None


def _signatures(operator: ScalarFunction) -> tuple[Signature[ScalarApply], ...]:
    """The signatures `operator` declares."""
    assert isinstance(operator, DeclaredScalarFunction), f"{operator.name} declares no signatures"
    return operator.signatures


def declared_result(operator: ScalarFunction, *elements: ElementType) -> PrimitiveType | None:
    """The result element type of the signature `operator` declares for
    exactly `elements`, or None."""
    signature = declared_signature(_signatures(operator), elements)
    return None if signature is None else signature.result


def declared_apply(operator: ScalarFunction, *elements: ElementType) -> Callable[..., Value]:
    """The implementation of the signature `operator` declares for exactly
    `elements`."""
    signature = declared_signature(_signatures(operator), elements)
    assert signature is not None, f"{operator.name} declares no signature for {elements}"
    return signature.apply


def scalar_signature(name: str, *arguments: NqlType) -> ScalarSignature:
    """The signature of the default catalog's scalar function `name` for
    arguments whose elements have the types `arguments`."""
    match SCALAR_FUNCTIONS[name].signature_for(arguments, TYPE_CATALOG):
        case ScalarSignature() as signature:
            return signature
        case str(message):
            raise AssertionError(f"{name}: {message}")
