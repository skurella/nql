"""Looks up the signature an operator declares for exactly some element
types, with no implicit conversion: for tests that build LQP nodes by hand
or apply a signature directly."""

from nql.functions.signatures import Signature
from nql.types.element import ElementType


def declared_signature[Declarer, Apply](
    signatures: tuple[Signature[Declarer, Apply], ...], arguments: tuple[ElementType, ...]
) -> Signature[Declarer, Apply] | None:
    """The one of `signatures` whose parameters are exactly `arguments`, or
    None."""
    for signature in signatures:
        if signature.parameters == arguments:
            return signature
    return None
