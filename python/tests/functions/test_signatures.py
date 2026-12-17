import pytest

from nql.functions.default_catalog import T
from nql.functions.kernels import Aggregate, AggregateSignature, ScalarOp, ScalarSignature
from nql.functions.patterns import ListPattern
from nql.functions.signatures import (
    CallSignature,
    Default,
    NoSignature,
    Parameter,
    ParameterList,
    PassedBy,
    Signature,
    SignatureChoice,
    check_signatures,
    choose_signature,
)
from nql.types.cardinality import Alignment, CatalogEntry
from nql.types.catalog import Conversion, TypeCatalog
from nql.types.default_catalog import FLOAT, INT, DefaultTypeCatalog
from nql.types.element import ListType, PrimitiveType
from nql.types.type import NqlType
from nql.values import Value
from tests.functions.signature_lookup import call_signature, positional


def _add(a: Value, b: Value) -> Value:
    return None


def _negate(a: Value) -> Value:
    return None


def _fold(values: list[Value]) -> Value:
    return None


def _scalar(*signatures: ScalarSignature) -> tuple[ScalarSignature, ...]:
    """`signatures`, declared by a scalar function of their own."""
    ScalarOp("f", signatures, takes_null_and_error_elements=False)
    return signatures


def _aggregate(*signatures: AggregateSignature) -> tuple[AggregateSignature, ...]:
    """`signatures`, declared by an aggregate of their own."""
    Aggregate("f", signatures, takes_error_elements=False)
    return signatures


def test_a_signature_with_the_wrong_number_of_parameters_is_rejected() -> None:
    with pytest.raises(AssertionError, match=r"takes 1 parameter\(s\), fewer than 2"):
        signature: ScalarSignature = Signature(positional(operand=INT), INT, _negate)
        check_signatures("-", (signature,), minimum=2)


def test_a_signature_with_too_many_parameters_is_rejected() -> None:
    signature: ScalarSignature = Signature(positional(left=INT, right=INT), INT, _add)
    with pytest.raises(AssertionError, match=r"takes 2 parameter\(s\), more than 1"):
        check_signatures("-", (signature,), minimum=1, maximum=1)


def test_no_signature_is_rejected() -> None:
    with pytest.raises(AssertionError, match="no signature"):
        check_signatures("nothing", (), minimum=1)


def test_signatures_naming_their_parameters_differently_are_rejected() -> None:
    signatures: tuple[ScalarSignature, ...] = (
        Signature(positional(left=INT, right=INT), INT, _add),
        Signature(positional(a=FLOAT, b=FLOAT), FLOAT, _add),
    )
    with pytest.raises(AssertionError, match="name them differently"):
        check_signatures("+", signatures, minimum=1)


def test_a_positional_parameter_has_no_default() -> None:
    with pytest.raises(AssertionError, match="positional and has a default"):
        Parameter(
            name="left",
            type=INT,
            passed_by=PassedBy.POSITION,
            default=Default.ALL_FIELDS,
            example=None,
        )


def test_a_signature_takes_only_parameters_passed_by_position() -> None:
    named = Parameter(
        name="left", type=INT, passed_by=PassedBy.NAME, default=Default.ALL_FIELDS, example=None
    )
    with pytest.raises(AssertionError, match="not passed by position"):
        Signature((named,), INT, _negate)


def test_a_signature_names_each_parameter_once() -> None:
    with pytest.raises(AssertionError, match="repeat a name"):
        Signature(positional(left=INT) + positional(left=INT), INT, _add)


def test_a_parameter_list_names_each_parameter_once() -> None:
    with pytest.raises(AssertionError, match="repeat a name"):
        ParameterList(positional(input=INT) + positional(input=INT))


def test_a_parameter_list_passes_a_parameter_by_position_before_those_passed_by_name() -> None:
    by = Parameter(
        name="by", type=None, passed_by=PassedBy.NAME, default=Default.ALL_FIELDS, example="{k}"
    )
    with pytest.raises(
        AssertionError, match="parameter 'input' is passed by position after one passed by name"
    ):
        ParameterList((by, *positional(input=INT)))


def test_a_parameter_list_gives_each_parameter_passed_by_name_a_default() -> None:
    by = Parameter(name="by", type=None, passed_by=PassedBy.NAME, default=None, example=None)
    with pytest.raises(AssertionError, match="passed by name and has no default"):
        ParameterList((by,))


def test_a_parameter_list_counts_the_parameters_passed_by_position() -> None:
    by = Parameter(
        name="by", type=None, passed_by=PassedBy.NAME, default=Default.ALL_FIELDS, example="{k}"
    )
    assert ParameterList((*positional(input=INT), by)).positional_count == 1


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


def _arithmetic(*types: PrimitiveType) -> tuple[ScalarSignature, ...]:
    signatures: list[ScalarSignature] = [
        Signature(positional(left=t, right=t), t, _add) for t in types
    ]
    return _scalar(*signatures)


def _one(primitive: PrimitiveType) -> NqlType:
    return NqlType(primitive, optional=False)


def _primitive(argument: NqlType) -> PrimitiveType:
    assert isinstance(argument.kind, PrimitiveType)
    return argument.kind


def _choice(
    signatures: tuple[ScalarSignature, ...],
    arguments: tuple[PrimitiveType, PrimitiveType],
    type_catalog: TypeCatalog,
) -> tuple[tuple[PrimitiveType, ...], tuple[PrimitiveType | None, ...]] | NoSignature:
    """The chosen signature's parameters and the target of each argument's
    conversion, or why there is none."""
    match choose_signature(signatures, tuple(_one(a) for a in arguments), type_catalog):
        case SignatureChoice(signature=signature, conversions=conversions):
            targets = tuple(None if c is None else c.target for c in conversions)
            return tuple(_primitive(t) for t in signature.parameter_types), targets
        case NoSignature() as no_signature:
            return no_signature


def test_only_signatures_with_as_many_parameters_as_arguments_are_considered() -> None:
    """`-` has a signature of one parameter beside those of two; a call of
    one argument considers only the former."""
    type_catalog = _type_catalog((INT, FLOAT))
    negation: ScalarSignature = Signature(positional(operand=FLOAT), FLOAT, _negate)
    signatures = (*_arithmetic(INT), *_scalar(negation))
    match choose_signature(signatures, (_one(INT),), type_catalog):
        case SignatureChoice(signature=signature, conversions=conversions):
            assert signature.declared is negation
            assert [None if c is None else c.target for c in conversions] == [FLOAT]
        case NoSignature():
            raise AssertionError("no signature chosen")


def test_an_exact_match_wins_over_a_conversion() -> None:
    type_catalog = _type_catalog((INT, FLOAT))
    assert _choice(_arithmetic(INT, FLOAT), (INT, INT), type_catalog) == ((INT, INT), (None, None))


def test_an_argument_is_converted_to_match() -> None:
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


def test_a_conversion_not_declared_implicit_does_not_match() -> None:
    type_catalog = DefaultTypeCatalog(
        primitives=(INT, FLOAT),
        conversions=(Conversion(INT, FLOAT, implicit=False, apply=_convert),),
    )
    assert _choice(_arithmetic(FLOAT), (INT, FLOAT), type_catalog) is NoSignature.NONE_MATCHES


def test_a_chain_of_conversions_is_not_followed() -> None:
    type_catalog = _type_catalog((INT8, INT), (INT, FLOAT))
    assert _choice(_arithmetic(FLOAT), (INT8, FLOAT), type_catalog) is NoSignature.NONE_MATCHES


def test_several_signatures_with_the_fewest_conversions_tie() -> None:
    type_catalog = _type_catalog((INT, FLOAT), (INT, DECIMAL))
    signatures = _arithmetic(FLOAT, DECIMAL)
    assert _choice(signatures, (INT, INT), type_catalog) is NoSignature.TIE
    assert _choice(signatures, (INT, DECIMAL), type_catalog) == (
        (DECIMAL, DECIMAL),
        (DECIMAL, None),
    )


def test_a_choice_converts_to_its_parameters() -> None:
    declared: ScalarSignature = Signature(positional(left=INT, right=INT), INT, _add)
    signature = call_signature(_scalar(declared), _one(INT), _one(INT))
    with pytest.raises(AssertionError, match="a conversion to float for a parameter"):
        SignatureChoice(signature, (Conversion(INT8, FLOAT, implicit=True, apply=_convert), None))
    with pytest.raises(AssertionError, match="1 conversions for parameters"):
        SignatureChoice(signature, (None,))


def test_a_call_signature_holds_the_types_its_parameters_matched_and_the_result() -> None:
    type_catalog = _type_catalog((INT, FLOAT))
    match choose_signature(_arithmetic(INT, FLOAT), (_one(INT), _one(FLOAT)), type_catalog):
        case SignatureChoice(signature=signature):
            assert signature.parameter_types == (_one(FLOAT), _one(FLOAT))
            assert signature.result == _one(FLOAT)
            assert signature.declared.parameter_patterns == (FLOAT, FLOAT)
            assert signature.apply is _add
        case NoSignature():
            raise AssertionError("no signature chosen")


def test_a_variable_gives_the_result_the_type_it_matched() -> None:
    rows = Alignment(CatalogEntry("rows"))
    optional_item = NqlType(INT, optional=True)
    argument = NqlType(ListType(rows, optional_item), optional=False)
    declared: AggregateSignature = Signature(positional(operand=ListPattern(T)), T, _fold)
    match choose_signature(_aggregate(declared), (argument,), _type_catalog()):
        case SignatureChoice(signature=signature, conversions=conversions):
            assert signature.parameter_types == (argument,)
            assert signature.result == optional_item
            assert conversions == (None,)
        case NoSignature():
            raise AssertionError("no signature chosen")


def test_a_converted_list_argument_keeps_its_alignment() -> None:
    rows = Alignment(CatalogEntry("rows"))
    argument = NqlType(ListType(rows, _one(INT)), optional=False)
    declared: AggregateSignature = Signature(positional(operand=ListPattern(FLOAT)), FLOAT, _fold)
    match choose_signature(_aggregate(declared), (argument,), _type_catalog((INT, FLOAT))):
        case SignatureChoice(signature=signature):
            assert signature.parameter_types == (
                NqlType(ListType(rows, _one(FLOAT)), optional=False),
            )
        case NoSignature():
            raise AssertionError("no signature chosen")


# --- declaration checks ---------------------------------------------------------


def test_a_result_variable_is_in_a_parameter() -> None:
    with pytest.raises(AssertionError, match="that no parameter has"):
        Signature(positional(operand=ListPattern(INT)), T, _fold)


def test_a_variable_is_in_one_parameter_only() -> None:
    with pytest.raises(AssertionError, match="a variable in more than one parameter"):
        Signature(positional(left=T, right=T), T, _add)


def test_a_signature_with_the_same_number_of_parameters_names_them_alike() -> None:
    first: ScalarSignature = Signature(positional(left=INT, right=INT), INT, _add)
    second: ScalarSignature = Signature(positional(a=FLOAT, b=FLOAT), FLOAT, _add)
    with pytest.raises(AssertionError, match="name them differently"):
        check_signatures("+", (first, second), minimum=1)


def test_a_call_signature_has_the_types_its_declared_patterns_match() -> None:
    declared: ScalarSignature = Signature(positional(left=INT, right=INT), INT, _add)
    _scalar(declared)
    CallSignature(declared, (_one(INT), _one(INT)))
    with pytest.raises(AssertionError, match="do not match the types"):
        CallSignature(declared, (_one(INT), _one(FLOAT)))
    with pytest.raises(AssertionError, match="1 arguments for 2 patterns"):
        CallSignature(declared, (_one(INT),))


def test_a_call_signature_has_the_result_its_declared_pattern_gives() -> None:
    declared: ScalarSignature = Signature(positional(left=INT, right=INT), FLOAT, _add)
    _scalar(declared)
    assert CallSignature(declared, (_one(INT), _one(INT))).result == _one(FLOAT)
    rows = Alignment(CatalogEntry("rows"))
    argument = NqlType(ListType(rows, _one(INT)), optional=False)
    variable: AggregateSignature = Signature(positional(operand=ListPattern(T)), T, _fold)
    _aggregate(variable)
    assert CallSignature(variable, (argument,)).result == _one(INT)


def test_a_call_signature_has_an_operand_that_is_already_cast() -> None:
    """`avg` takes a list of floats: a list of ints is cast before the
    call signature, which does not convert."""
    declared: AggregateSignature = Signature(positional(operand=ListPattern(FLOAT)), FLOAT, _fold)
    _aggregate(declared)
    rows = Alignment(CatalogEntry("rows"))
    uncast = NqlType(ListType(rows, _one(INT)), optional=False)
    with pytest.raises(AssertionError, match="do not match the types"):
        CallSignature(declared, (uncast,))


def test_a_call_signature_is_of_a_signature_that_a_function_declares() -> None:
    undeclared: ScalarSignature = Signature(positional(operand=INT), INT, _negate)
    with pytest.raises(AssertionError, match="is declared by no function"):
        CallSignature(undeclared, (_one(INT),))
