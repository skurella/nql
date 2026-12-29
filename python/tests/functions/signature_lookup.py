"""Looks up the signature an operator declares for exactly some primitives,
with no implicit conversion, and makes the call signature of a declared one:
for tests that build LQP nodes by hand or apply a signature directly."""

from collections.abc import Callable

from nql.functions.declarations import AggregateFunction
from nql.functions.default_catalog import SCALAR_FUNCTIONS
from nql.functions.kernels import (
    AggregateCallSignature,
    ScalarCallSignature,
    ScalarOp,
    ScalarSignature,
)
from nql.functions.patterns import ResultPattern, TypePattern
from nql.functions.signatures import (
    CallSignature,
    Parameter,
    Signature,
    SignatureChoice,
    choose_signature,
    positional_parameter,
)
from nql.types.cardinality import Axis
from nql.types.default_catalog import TYPE_CATALOG
from nql.types.element import ElementType, Kind, PrimitiveType
from nql.types.type import NqlType, wrap
from nql.values import Value
from tests.catalogs import table_alignment


def positional[Pattern: TypePattern](**elements: Pattern) -> tuple[Parameter[Pattern], ...]:
    """Parameters passed by position, each named by its keyword and of the
    type pattern it is given."""
    return tuple(positional_parameter(name, pattern) for name, pattern in elements.items())


def declared_signature(
    signatures: tuple[ScalarSignature, ...], arguments: tuple[ElementType, ...]
) -> ScalarSignature | None:
    """The one of `signatures` whose parameters are exactly `arguments`, or
    None."""
    for signature in signatures:
        if signature.parameter_patterns == arguments:
            return signature
    return None


def declared_result(operator: ScalarOp, *primitives: ElementType) -> PrimitiveType | None:
    """The result primitive of the signature `operator` declares for
    exactly `primitives`, or None."""
    signature = declared_signature(operator.signatures, primitives)
    return None if signature is None else signature.result


def declared_apply(operator: ScalarOp, *primitives: ElementType) -> Callable[..., Value]:
    """The implementation of the signature `operator` declares for
    exactly `primitives`."""
    signature = declared_signature(operator.signatures, primitives)
    assert signature is not None, f"{operator.name} declares no signature for {primitives}"
    return signature.apply


def call_signature[Declarer, Apply, Pattern: TypePattern, Result: ResultPattern](
    signatures: tuple[Signature[Declarer, Apply, Pattern, Result], ...], *arguments: NqlType
) -> CallSignature[Declarer, Apply, Pattern, Result]:
    """The call signature that a call of `arguments` gets through
    `choose_signature` among `signatures`: an operator's for the types of its
    operands, an aggregate's for the list it folds, as the LQP builder
    chooses it."""
    match choose_signature(signatures, arguments, TYPE_CATALOG):
        case SignatureChoice(signature=chosen):
            return chosen
        case no_signature:
            raise AssertionError(f"{no_signature} for {arguments}")


def list_of(element: Kind, *, optional: bool = False) -> NqlType:
    """A list of `element`, one per row of the enclosing context, with an
    alignment of its own."""
    return wrap(NqlType(element, optional=optional), (Axis(table_alignment(), optional=False),))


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


def aggregate_signature(
    function: AggregateFunction, element: ElementType
) -> AggregateCallSignature:
    """`function`'s call signature for a list of `element`."""
    return call_signature(function.signatures, list_of(element))
