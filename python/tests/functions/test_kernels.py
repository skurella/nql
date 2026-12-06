import pytest

from nql.functions.kernels import (
    BinaryApply,
    BinaryOp,
    NoSignature,
    Signature,
    SignatureChoice,
    UnaryApply,
    UnaryOp,
    check_signatures,
    choose_signature,
)
from nql.types.catalog import Conversion, TypeCatalog
from nql.types.default_catalog import FLOAT, INT, DefaultTypeCatalog
from nql.types.element import PrimitiveType
from nql.values import Value


def _add(a: Value, b: Value) -> Value:
    return None


def _negate(a: Value) -> Value:
    return None


def test_a_signature_with_the_wrong_number_of_parameters_is_rejected() -> None:
    with pytest.raises(AssertionError, match=r"takes 1 parameter\(s\), not 2"):
        signature: Signature[UnaryOp, UnaryApply] = Signature((INT,), INT, _negate)
        check_signatures("-", (signature,), 2)


def test_a_binary_operator_declaring_a_parameter_list_twice_is_rejected() -> None:
    with pytest.raises(AssertionError, match="declared twice"):
        BinaryOp("+", (Signature((INT, INT), INT, _add), Signature((INT, INT), FLOAT, _add)))


def test_a_unary_operator_declaring_a_parameter_list_twice_is_rejected() -> None:
    with pytest.raises(AssertionError, match="declared twice"):
        UnaryOp("-", (Signature((INT,), INT, _negate), Signature((INT,), FLOAT, _negate)))


def test_a_signature_declared_by_two_operators_is_rejected() -> None:
    signature: Signature[UnaryOp, UnaryApply] = Signature((INT,), INT, _negate)
    UnaryOp("-", (signature,))
    with pytest.raises(AssertionError, match="already declared by"):
        UnaryOp("-", (signature,))


def test_an_operator_binds_the_signatures_it_declares() -> None:
    signature: Signature[UnaryOp, UnaryApply] = Signature((INT,), INT, _negate)
    negate = UnaryOp("-", (signature,))
    assert signature.declared_by is negate


# --- choose_signature ---------------------------------------------------------

INT8 = PrimitiveType("int8")
DECIMAL = PrimitiveType("decimal")


def _convert(value: Value) -> Value:
    return value


def _type_catalog(*implicit: tuple[PrimitiveType, PrimitiveType]) -> TypeCatalog:
    return DefaultTypeCatalog(
        primitives=(INT8, INT, FLOAT, DECIMAL),
        conversions=tuple(
            Conversion(source, target, implicit=True, apply=_convert) for source, target in implicit
        ),
    )


def _arithmetic(*types: PrimitiveType) -> tuple[Signature[BinaryOp, BinaryApply], ...]:
    return tuple(Signature((t, t), t, _add) for t in types)


def _choice(
    signatures: tuple[Signature[BinaryOp, BinaryApply], ...],
    arguments: tuple[PrimitiveType, PrimitiveType],
    type_catalog: TypeCatalog,
) -> tuple[tuple[PrimitiveType, ...], tuple[PrimitiveType | None, ...]] | NoSignature:
    """The chosen signature's parameters and the target of each argument's
    conversion, or why there is none."""
    match choose_signature(signatures, arguments, type_catalog):
        case SignatureChoice(signature=signature, conversions=conversions):
            targets = tuple(None if c is None else c.target for c in conversions)
            return signature.parameters, targets
        case NoSignature() as no_signature:
            return no_signature


def test_an_exact_match_wins_over_a_conversion() -> None:
    type_catalog = _type_catalog((INT, FLOAT))
    assert _choice(_arithmetic(INT, FLOAT), (INT, INT), type_catalog) == ((INT, INT), (None, None))


def test_an_argument_is_converted_to_fit() -> None:
    type_catalog = _type_catalog((INT, FLOAT))
    assert _choice(_arithmetic(INT, FLOAT), (INT, FLOAT), type_catalog) == (
        (FLOAT, FLOAT),
        (FLOAT, None),
    )


def test_the_fewest_conversions_win() -> None:
    """(float, float) needs one conversion and (decimal, decimal) two, so
    (float, float) is chosen."""
    type_catalog = _type_catalog((INT, FLOAT), (INT, DECIMAL), (FLOAT, DECIMAL))
    signatures = _arithmetic(DECIMAL, FLOAT)
    assert _choice(signatures, (INT, FLOAT), type_catalog) == ((FLOAT, FLOAT), (FLOAT, None))


def test_a_conversion_not_declared_implicit_does_not_fit() -> None:
    type_catalog = DefaultTypeCatalog(
        primitives=(INT, FLOAT),
        conversions=(Conversion(INT, FLOAT, implicit=False, apply=_convert),),
    )
    assert _choice(_arithmetic(FLOAT), (INT, FLOAT), type_catalog) is NoSignature.NONE_FITS


def test_a_chain_of_conversions_is_not_followed() -> None:
    type_catalog = _type_catalog((INT8, INT), (INT, FLOAT))
    assert _choice(_arithmetic(FLOAT), (INT8, FLOAT), type_catalog) is NoSignature.NONE_FITS


def test_several_signatures_with_the_fewest_conversions_tie() -> None:
    type_catalog = _type_catalog((INT, FLOAT), (INT, DECIMAL))
    signatures = _arithmetic(FLOAT, DECIMAL)
    assert _choice(signatures, (INT, INT), type_catalog) is NoSignature.TIE
    assert _choice(signatures, (INT, DECIMAL), type_catalog) == (
        (DECIMAL, DECIMAL),
        (DECIMAL, None),
    )


def test_a_choice_converts_to_its_parameters() -> None:
    signature: Signature[BinaryOp, BinaryApply] = Signature((INT, INT), INT, _add)
    with pytest.raises(AssertionError, match="a conversion to float for a parameter int"):
        SignatureChoice(signature, (Conversion(INT8, FLOAT, implicit=True, apply=_convert), None))
    with pytest.raises(AssertionError, match="1 conversions for parameters"):
        SignatureChoice(signature, (None,))
