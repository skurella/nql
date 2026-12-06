import pytest

from nql.functions import default_catalog
from nql.functions.declarations import AggregateFunction, ScalarAggregateFunction
from nql.functions.kernels import AggregateSignature
from nql.functions.signatures import Signature
from nql.types.cardinality import Axis
from nql.types.catalog import Conversion
from nql.types.default_catalog import FLOAT, INT, TEXT, TIMESTAMP, TYPE_CATALOG, DefaultTypeCatalog
from nql.types.element import BOOL, ElementType, PrimitiveType, StructType
from nql.types.type import NqlType
from nql.values import Value
from tests.catalogs import table_alignment
from tests.functions.function_catalog_lookups import (
    aggregate,
    aggregate_result,
    apply_aggregate,
    one,
)

NON_NUMERIC_ELEMENTS: list[ElementType] = [
    TEXT,
    BOOL,
    TIMESTAMP,
    StructType(fields=()),
]


# --- signature_for: sum / min / max -----------------------------------------------


def test_sum_preserves_the_numeric_kind() -> None:
    assert aggregate_result("sum", one(INT)) == NqlType(INT, optional=False)
    assert aggregate_result("sum", one(FLOAT)) == NqlType(FLOAT, optional=False)


@pytest.mark.parametrize("op_name", ["min", "max"])
def test_min_max_preserve_the_numeric_kind_and_are_optional(op_name: str) -> None:
    assert aggregate_result(op_name, one(INT)) == NqlType(INT, optional=True)
    assert aggregate_result(op_name, one(FLOAT)) == NqlType(FLOAT, optional=True)


@pytest.mark.parametrize("op_name", ["sum", "min", "max", "avg"])
@pytest.mark.parametrize("element", NON_NUMERIC_ELEMENTS)
def test_numeric_aggregates_reject_non_numeric(op_name: str, element: ElementType) -> None:
    assert (
        aggregate_result(op_name, one(element))
        == f"aggregate '{op_name}' not supported for this type"
    )


# --- signature_for: avg -----------------------------------------------------------


@pytest.mark.parametrize("element", [INT, FLOAT])
def test_avg_gives_an_optional_float(element: ElementType) -> None:
    assert aggregate_result("avg", one(element)) == NqlType(FLOAT, optional=True)


# --- signature_for: implicit casts ---------------------------------------------------


def test_avg_of_ints_takes_them_as_floats() -> None:
    match aggregate("avg").signature_for(one(INT), TYPE_CATALOG):
        case AggregateSignature(element=element, result=result):
            assert element == one(FLOAT)
            assert result == one(FLOAT, optional=True)
        case other:
            raise AssertionError(other)


def test_sum_of_ints_takes_them_as_ints() -> None:
    match aggregate("sum").signature_for(one(INT), TYPE_CATALOG):
        case AggregateSignature(element=element):
            assert element == one(INT)
        case other:
            raise AssertionError(other)


def test_signature_for_keeps_the_element_checks() -> None:
    a_list = NqlType(INT, (Axis(table_alignment(), optional=False),), optional=False)
    assert "takes a list of scalar elements" in str(
        aggregate("avg").signature_for(a_list, TYPE_CATALOG)
    )
    assert aggregate("avg").signature_for(one(INT, optional=True), TYPE_CATALOG) == (
        "aggregate 'avg' takes a list of elements that are not optional"
    )
    assert aggregate("avg").signature_for(one(TEXT), TYPE_CATALOG) == (
        "aggregate 'avg' not supported for this type"
    )


def _identity(value: Value) -> Value:
    return value


def test_a_tie_between_signatures_is_ambiguous() -> None:
    """With `int -> float` and `int -> decimal` both implicit,
    `avg` of ints fits the float and the decimal signature alike."""
    decimal = PrimitiveType("decimal")
    type_catalog = DefaultTypeCatalog(
        primitives=(INT, FLOAT, TEXT, decimal),
        conversions=(
            Conversion(INT, FLOAT, implicit=True, apply=_identity),
            Conversion(INT, decimal, implicit=True, apply=_identity),
        ),
    )
    avg = ScalarAggregateFunction(
        "avg",
        signatures=(
            Signature((FLOAT,), FLOAT, _identity_fold),
            Signature((decimal,), decimal, _identity_fold),
        ),
        optional_result=True,
        takes_error_elements=False,
    )
    assert avg.signature_for(one(INT), type_catalog) == (
        "aggregate 'avg' is ambiguous for this type:"
        " several signatures need the same number of conversions"
    )
    match avg.signature_for(one(decimal), type_catalog):
        case AggregateSignature(element=element):
            assert element == one(decimal)
        case other:
            raise AssertionError(other)


def _identity_fold(values: list[Value]) -> Value:
    return None


# --- signature_for: elements only count and single take ------------------------------


@pytest.mark.parametrize("op_name", ["sum", "min", "max", "avg", "any", "all"])
def test_scalar_aggregates_reject_lists_and_optional_elements(op_name: str) -> None:
    element = BOOL if op_name in ("any", "all") else INT
    a_list = NqlType(element, (Axis(table_alignment(), optional=False),), optional=False)
    assert "takes a list of scalar elements" in str(aggregate_result(op_name, a_list))
    assert aggregate_result(op_name, one(element, optional=True)) == (
        f"aggregate '{op_name}' takes a list of elements that are not optional"
    )


# --- apply: sum ---------------------------------------------------------------


def test_sum_apply_zero_for_empty() -> None:
    int_zero = apply_aggregate("sum", INT, [])
    assert int_zero == 0
    assert type(int_zero) is int
    float_zero = apply_aggregate("sum", FLOAT, [])
    assert float_zero == 0.0
    assert type(float_zero) is float


def test_sum_apply_int_column() -> None:
    assert apply_aggregate("sum", INT, [1, 2, 3]) == 6


def test_sum_apply_float_column() -> None:
    assert apply_aggregate("sum", FLOAT, [1.5, 2.5, 1.0]) == 5.0


def test_sum_apply_rejects_bool_at_runtime() -> None:
    with pytest.raises(AssertionError):
        apply_aggregate("sum", INT, [True, False, True])


# --- apply: min / max ---------------------------------------------------------


def test_min_apply_int() -> None:
    assert apply_aggregate("min", INT, [5, 2, 8, 1, 4]) == 1


def test_max_apply_int() -> None:
    assert apply_aggregate("max", INT, [5, 2, 8, 1, 4]) == 8


def test_min_apply_float() -> None:
    assert apply_aggregate("min", FLOAT, [3.14, 2.71, 1.41]) == 1.41


def test_max_apply_float() -> None:
    assert apply_aggregate("max", FLOAT, [3.14, 2.71, 1.41]) == 3.14


@pytest.mark.parametrize("op_name", ["min", "max"])
def test_min_max_apply_gives_null_on_empty(op_name: str) -> None:
    assert apply_aggregate(op_name, INT, []) is None


@pytest.mark.parametrize("op_name", ["min", "max"])
def test_min_max_apply_rejects_bool_at_runtime(op_name: str) -> None:
    with pytest.raises(AssertionError):
        apply_aggregate(op_name, INT, [True, False])


# --- apply: avg ---------------------------------------------------------------


def test_avg_apply_float_column() -> None:
    assert apply_aggregate("avg", FLOAT, [1.0, 2.0, 4.0]) == 7.0 / 3.0


def test_avg_apply_gives_null_on_empty() -> None:
    assert apply_aggregate("avg", FLOAT, []) is None


def test_avg_apply_rejects_ints_at_runtime() -> None:
    """`avg` of ints is cast to floats first, so an int reaching it is a bug."""
    with pytest.raises(AssertionError, match="1 is not a value of float"):
        apply_aggregate("avg", FLOAT, [1, 2])


# --- registry shape -----------------------------------------------------------


def test_registry_has_all_ops() -> None:
    aggregates = {
        name
        for name, function in default_catalog.LIST_FUNCTIONS.items()
        if isinstance(function, AggregateFunction)
    }
    assert aggregates == {"sum", "min", "max", "avg"}


def test_registry_op_names_match_keys() -> None:
    for key, op in default_catalog.LIST_FUNCTIONS.items():
        assert op.name == key


# --- apply: error values ------------------------------------------------------


@pytest.mark.parametrize("op_name", ["sum", "min", "max", "avg"])
def test_other_aggregates_do_not_take_error_elements(op_name: str) -> None:
    assert not aggregate(op_name).takes_error_elements
