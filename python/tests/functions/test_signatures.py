import pytest

from nql.functions.kernels import ScalarApply, ScalarOp
from nql.functions.signatures import (
    CallSignature,
    Default,
    NoSignature,
    Parameter,
    PassedBy,
    Signature,
    SignatureChoice,
    check_signatures,
    choose_signature,
)
from nql.types.catalog import Conversion, TypeCatalog
from nql.types.default_catalog import FLOAT, INT, DefaultTypeCatalog
from nql.types.element import PrimitiveType
from nql.values import Value
from tests.functions.signature_lookup import called, positional


def _add(a: Value, b: Value) -> Value:
    return None


def _negate(a: Value) -> Value:
    return None


def test_a_signature_with_the_wrong_number_of_parameters_is_rejected() -> None:
    with pytest.raises(AssertionError, match=r"takes 1 parameter\(s\), fewer than 2"):
        signature: Signature[ScalarOp, ScalarApply] = Signature(
            positional(operand=INT), INT, _negate
        )
        check_signatures("-", (signature,), minimum=2)


def test_a_signature_with_too_many_parameters_is_rejected() -> None:
    signature: Signature[ScalarOp, ScalarApply] = Signature(
        positional(left=INT, right=INT), INT, _add
    )
    with pytest.raises(AssertionError, match=r"takes 2 parameter\(s\), more than 1"):
        check_signatures("-", (signature,), minimum=1, maximum=1)


def test_a_positional_parameter_has_no_default() -> None:
    with pytest.raises(AssertionError, match="positional and has a default"):
        Parameter("left", INT, PassedBy.POSITION, Default.ALL_FIELDS, None, variadic=False)


def test_a_signature_takes_only_parameters_passed_by_position_or_variadic() -> None:
    named = Parameter("left", INT, PassedBy.NAME, Default.ALL_FIELDS, None, variadic=False)
    with pytest.raises(AssertionError, match="not passed by position"):
        Signature((named,), INT, _negate)


def test_a_signature_names_each_parameter_once() -> None:
    with pytest.raises(AssertionError, match="repeat a name"):
        Signature(positional(left=INT) + positional(left=INT), INT, _add)


def _variadic(element: PrimitiveType = INT) -> Parameter[PrimitiveType]:
    return Parameter("fields", element, PassedBy.NAME, None, None, variadic=True)


def test_a_variadic_parameter_is_passed_by_name_and_has_no_default() -> None:
    with pytest.raises(AssertionError, match="variadic and passed by position"):
        Parameter("fields", INT, PassedBy.POSITION, None, None, variadic=True)
    with pytest.raises(AssertionError, match="variadic and has a default"):
        Parameter("fields", INT, PassedBy.NAME, Default.ALL_FIELDS, None, variadic=True)


def test_a_signature_has_at_most_one_variadic_parameter_and_it_is_last() -> None:
    other = Parameter("others", INT, PassedBy.NAME, None, None, variadic=True)
    with pytest.raises(AssertionError, match="several variadic"):
        Signature((_variadic(), other), INT, _negate)
    with pytest.raises(AssertionError, match="variadic parameter 'fields' is not last"):
        Signature((_variadic(), *positional(head=INT)), INT, _negate)
    Signature((*positional(head=INT), _variadic()), INT, _negate)


def test_signatures_are_duplicates_when_their_parameters_are_passed_the_same_way() -> None:
    """A signature that takes ints by position and one that takes any number
    of ints by name declare different parameters."""
    by_position: Signature[ScalarOp, ScalarApply] = Signature(positional(a=INT), INT, _negate)
    by_name: Signature[ScalarOp, ScalarApply] = Signature((_variadic(),), INT, _negate)
    check_signatures("f", (by_position, by_name), minimum=1)
    again: Signature[ScalarOp, ScalarApply] = Signature((_variadic(),), FLOAT, _add)
    with pytest.raises(AssertionError, match="a signature is declared twice"):
        check_signatures("f", (by_name, again), minimum=1)


# --- for_call -----------------------------------------------------------------


def test_a_signature_without_a_variadic_parameter_is_used_as_declared() -> None:
    signature: Signature[ScalarOp, ScalarApply] = Signature(
        positional(left=INT, right=INT), INT, _add
    )
    call_signature = signature.for_call(2, ())
    assert call_signature is not None
    assert call_signature.parameters == signature.parameters
    assert call_signature.declared is signature
    assert call_signature.result == INT


def test_a_signature_is_not_used_by_a_call_with_another_number_of_positional_arguments() -> None:
    """`-` has signatures of one and of two parameters."""
    negation: Signature[ScalarOp, ScalarApply] = Signature(positional(operand=INT), INT, _negate)
    assert negation.for_call(2, ()) is None
    assert negation.for_call(0, ()) is None


def test_a_signature_without_a_variadic_parameter_is_not_used_by_a_call_with_names() -> None:
    negation: Signature[ScalarOp, ScalarApply] = Signature(positional(operand=INT), INT, _negate)
    with pytest.raises(AssertionError, match="binds a signature with no variadic"):
        negation.for_call(1, ("a",))


def test_a_variadic_parameter_becomes_a_parameter_per_name_of_its_type() -> None:
    signature: Signature[ScalarOp, ScalarApply] = Signature(
        (*positional(head=INT), _variadic(FLOAT)), INT, _add
    )
    call_signature = signature.for_call(1, ("b", "a"))
    assert call_signature is not None
    assert call_signature.parameters == (
        *positional(head=INT),
        Parameter("b", FLOAT, PassedBy.NAME, None, None, variadic=False),
        Parameter("a", FLOAT, PassedBy.NAME, None, None, variadic=False),
    )
    assert call_signature.parameter_types == (INT, FLOAT, FLOAT)


def test_a_variadic_parameter_becomes_no_parameter_for_a_call_without_names() -> None:
    signature: Signature[ScalarOp, ScalarApply] = Signature((_variadic(),), INT, _add)
    call_signature = signature.for_call(0, ())
    assert call_signature is not None
    assert call_signature.parameters == ()
    assert signature.for_call(1, ()) is None


def test_a_call_signature_has_no_variadic_parameter_and_each_name_once() -> None:
    signature: Signature[ScalarOp, ScalarApply] = Signature(
        (*positional(head=INT), _variadic()), INT, _add
    )
    with pytest.raises(AssertionError, match="include a variadic one"):
        CallSignature(signature, (*positional(head=INT), _variadic()))
    named = Parameter("a", INT, PassedBy.NAME, None, None, variadic=False)
    with pytest.raises(AssertionError, match="repeat a name"):
        CallSignature(signature, (*positional(head=INT), named, named))


def test_a_call_signature_starts_with_the_declared_parameters_passed_by_position() -> None:
    signature: Signature[ScalarOp, ScalarApply] = Signature(
        (*positional(head=INT), _variadic()), INT, _add
    )
    named = Parameter("a", INT, PassedBy.NAME, None, None, variadic=False)
    with pytest.raises(AssertionError, match="do not start with the parameters"):
        CallSignature(signature, (*positional(other=INT), named))
    with pytest.raises(AssertionError, match="do not start with the parameters"):
        CallSignature(signature, (named,))


def test_a_call_signature_without_names_applies_the_declared_implementation_itself() -> None:
    signature: Signature[ScalarOp, ScalarApply] = Signature(
        positional(left=INT, right=INT), INT, _add
    )
    assert called(signature, 2).apply is signature.apply


def test_a_call_signature_gives_arguments_passed_by_name_to_the_implementation_by_keyword() -> None:
    def describe(head: Value, **fields: Value) -> Value:
        keywords: list[Value] = [f"{name}={value}" for name, value in fields.items()]
        return [head, keywords]

    signature: Signature[ScalarOp, ScalarApply] = Signature(
        (*positional(head=INT), _variadic()), INT, describe
    )
    assert called(signature, 1, "b", "a").apply(1, 2, 3) == [1, ["b=2", "a=3"]]
    assert called(signature, 1).apply(1) == [1, []]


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


def _arithmetic(*types: PrimitiveType) -> tuple[Signature[ScalarOp, ScalarApply], ...]:
    return tuple(Signature(positional(left=t, right=t), t, _add) for t in types)


def _choice(
    signatures: tuple[Signature[ScalarOp, ScalarApply], ...],
    arguments: tuple[PrimitiveType, PrimitiveType],
    type_catalog: TypeCatalog,
) -> tuple[tuple[PrimitiveType, ...], tuple[PrimitiveType | None, ...]] | NoSignature:
    """The chosen signature's parameters and the target of each argument's
    conversion, or why there is none."""
    match choose_signature(signatures, len(arguments), (), arguments, type_catalog):
        case SignatureChoice(signature=signature, conversions=conversions):
            targets = tuple(None if c is None else c.target for c in conversions)
            return signature.parameter_types, targets
        case NoSignature() as no_signature:
            return no_signature


def test_only_signatures_with_as_many_parameters_as_arguments_are_considered() -> None:
    """`-` has a signature of one parameter beside those of two; a call of
    one argument considers only the former."""
    type_catalog = _type_catalog((INT, FLOAT))
    negation: Signature[ScalarOp, ScalarApply] = Signature(
        positional(operand=FLOAT), FLOAT, _negate
    )
    match choose_signature((*_arithmetic(INT), negation), 1, (), (INT,), type_catalog):
        case SignatureChoice(signature=signature, conversions=conversions):
            assert signature.declared is negation
            assert [None if c is None else c.target for c in conversions] == [FLOAT]
        case NoSignature():
            raise AssertionError("no signature chosen")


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
    signature: Signature[ScalarOp, ScalarApply] = Signature(
        positional(left=INT, right=INT), INT, _add
    )
    with pytest.raises(AssertionError, match="a conversion to float for a parameter int"):
        SignatureChoice(
            called(signature, 2), (Conversion(INT8, FLOAT, implicit=True, apply=_convert), None)
        )
    with pytest.raises(AssertionError, match="1 conversions for parameters"):
        SignatureChoice(called(signature, 2), (None,))


def test_a_call_with_names_chooses_among_the_signatures_with_a_variadic_parameter() -> None:
    type_catalog = _type_catalog((INT, FLOAT))
    by_name: Signature[ScalarOp, ScalarApply] = Signature((_variadic(FLOAT),), FLOAT, _add)
    match choose_signature((by_name,), 0, ("a", "b"), (INT, FLOAT), type_catalog):
        case SignatureChoice(signature=signature, conversions=conversions):
            assert [parameter.name for parameter in signature.parameters] == ["a", "b"]
            assert [None if c is None else c.target for c in conversions] == [FLOAT, None]
        case NoSignature():
            raise AssertionError("no signature chosen")
    assert (
        choose_signature((by_name,), 0, ("a",), (PrimitiveType("text"),), type_catalog)
        is NoSignature.NONE_FITS
    )


# --- CallSignature ------------------------------------------------------------


def _named(name: str, element: PrimitiveType = INT) -> Parameter[PrimitiveType]:
    return Parameter(name, element, PassedBy.NAME, None, None, variadic=False)


def test_a_call_signature_names_only_what_the_variadic_parameter_takes() -> None:
    plain: Signature[ScalarOp, ScalarApply] = Signature(positional(a=INT), INT, _negate)
    with pytest.raises(AssertionError, match="no variadic"):
        CallSignature(plain, (*plain.parameters, _named("x")))
    variadic: Signature[ScalarOp, ScalarApply] = Signature(
        (*positional(a=INT), _variadic()), INT, _negate
    )
    CallSignature(variadic, (*positional(a=INT), _named("x")))
    with pytest.raises(AssertionError, match="not of the variadic parameter's type"):
        CallSignature(variadic, (*positional(a=INT), _named("x", FLOAT)))
    with pytest.raises(AssertionError, match="has a default"):
        CallSignature(
            variadic,
            (
                *positional(a=INT),
                Parameter("x", INT, PassedBy.NAME, Default.ALL_FIELDS, None, variadic=False),
            ),
        )


def test_a_call_signature_has_one_implementation() -> None:
    signature: Signature[ScalarOp, ScalarApply] = Signature((_variadic(),), INT, _negate)
    call_signature = signature.for_call(0, ("x",))
    assert call_signature is not None
    assert call_signature.apply is call_signature.apply
