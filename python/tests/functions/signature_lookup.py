"""Looks up the signature an operator declares for exactly some element
types, with no implicit conversion: for tests that build LQP nodes by hand
or apply a signature directly."""

from collections.abc import Callable

from nql.functions.kernels import ScalarOp
from nql.functions.signatures import Parameter, PassedBy, Signature
from nql.types.element import ElementType, PrimitiveType
from nql.values import Value


def positional(
    types: tuple[PrimitiveType, ...], names: tuple[str, ...]
) -> tuple[Parameter[PrimitiveType], ...]:
    """Parameters named `names` of the element types `types`, passed by
    position."""
    return tuple(
        Parameter(name, type, PassedBy.POSITION, None)
        for name, type in zip(names, types, strict=True)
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
