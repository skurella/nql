import pytest

from nql.errors import ExecutionError
from nql.functions import language
from nql.functions.declarations import AggregateFunction
from nql.functions.default_catalog import FUNCTION_CATALOG
from nql.functions.kernels import AggregateSignature
from nql.types.cardinality import Axis
from nql.types.default_catalog import FLOAT, INT, TEXT, TIMESTAMP, TYPE_CATALOG
from nql.types.element import BOOL, ElementType, StructType
from nql.types.type import NqlType
from nql.values import ErrorValue
from tests.catalogs import table_alignment
from tests.functions.function_catalog_lookups import (
    aggregate,
    aggregate_result,
    apply_aggregate,
    binary_apply,
    one,
    operator_result,
)

NON_NUMERIC_ELEMENTS: list[ElementType] = [
    TEXT,
    BOOL,
    TIMESTAMP,
    StructType(fields=()),
]


# --- signatures: operators ----------------------------------------------------


@pytest.mark.parametrize("op_name", ["and", "or"])
def test_and_or_resolve_only_bools(op_name: str) -> None:
    op = FUNCTION_CATALOG.binary_operator(op_name)
    assert operator_result(op, BOOL, BOOL) == BOOL
    assert operator_result(op, BOOL, INT) is None


def test_not_resolves_only_bool() -> None:
    op = FUNCTION_CATALOG.unary_operator("not")
    assert operator_result(op, BOOL) == BOOL
    assert operator_result(op, INT) is None


# --- apply: operators ---------------------------------------------------------


@pytest.mark.parametrize(("op_name", "deciding"), [("and", False), ("or", True)])
def test_deciding_side_decides_over_null_and_error_values(op_name: str, deciding: bool) -> None:
    error = ErrorValue("division by zero")
    apply = binary_apply(op_name, BOOL, BOOL)
    assert apply(deciding, error) is deciding
    assert apply(error, deciding) is deciding
    assert apply(not deciding, error) == error
    assert apply(error, not deciding) == error
    assert apply(None, error) == error
    assert apply(None, deciding) is deciding
    assert apply(deciding, None) is deciding
    assert apply(None, not deciding) is None
    assert apply(None, None) is None


def test_and_or_take_null_and_error_elements() -> None:
    assert FUNCTION_CATALOG.binary_operator("and").takes_null_and_error_elements
    assert FUNCTION_CATALOG.binary_operator("or").takes_null_and_error_elements
    assert not FUNCTION_CATALOG.unary_operator("not").takes_null_and_error_elements


# --- signature_for: count ---------------------------------------------------------


@pytest.mark.parametrize("element", [INT, FLOAT, *NON_NUMERIC_ELEMENTS])
def test_count_gives_int_for_any_element(element: ElementType) -> None:
    int_type = NqlType(INT, optional=False)
    assert aggregate_result("count", one(element)) == int_type
    assert aggregate_result("count", one(element, optional=True)) == int_type
    assert (
        aggregate_result(
            "count", NqlType(element, (Axis(table_alignment(), optional=False),), optional=False)
        )
        == int_type
    )


def test_count_takes_its_element_as_it_is() -> None:
    match aggregate("count").signature_for(one(INT, optional=True), TYPE_CATALOG):
        case AggregateSignature(element=element):
            assert element == one(INT, optional=True)
        case other:
            raise AssertionError(other)


# --- signature_for: any / all -----------------------------------------------------


@pytest.mark.parametrize("op_name", ["any", "all"])
def test_any_all_give_bool(op_name: str) -> None:
    assert aggregate_result(op_name, one(BOOL)) == NqlType(BOOL, optional=False)


@pytest.mark.parametrize("op_name", ["any", "all"])
@pytest.mark.parametrize("element", [INT, FLOAT, TEXT, TIMESTAMP, StructType(fields=())])
def test_any_all_reject_non_bool(op_name: str, element: ElementType) -> None:
    assert aggregate_result(op_name, one(element)) == (
        f"aggregate '{op_name}' not supported for this type"
    )


# --- signature_for: single -----------------------------------------------------------


@pytest.mark.parametrize("element", [INT, FLOAT, *NON_NUMERIC_ELEMENTS])
def test_single_gives_its_element_type(element: ElementType) -> None:
    assert aggregate_result("single", one(element)) == one(element)
    assert aggregate_result("single", one(element, optional=True)) == one(element, optional=True)


def test_single_gives_a_list_element_as_it_is() -> None:
    lists = NqlType(INT, (Axis(table_alignment(), optional=True),), optional=False)
    assert aggregate_result("single", lists) == lists


# --- apply: count -------------------------------------------------------------


def test_count_apply_zero_for_empty() -> None:
    assert apply_aggregate("count", INT, []) == 0


def test_count_apply_counts_struct_rows() -> None:
    assert apply_aggregate("count", StructType(fields=()), [{"a": 1}, {"a": 2}, {"a": 3}]) == 3


def test_count_apply_counts_scalar_rows() -> None:
    assert apply_aggregate("count", INT, [10, 20, 30]) == 3


# --- apply: single --------------------------------------------------------------


@pytest.mark.parametrize("element", [7, None, ErrorValue("boom"), [1, 2], {"a": 1}])
def test_single_apply_gives_its_one_element_as_is(element: object) -> None:
    assert apply_aggregate("single", INT, [element]) == element  # type: ignore[list-item]


@pytest.mark.parametrize(("values", "count"), [([], 0), ([1, 2], 2), ([1, ErrorValue("x")], 2)])
def test_single_apply_rejects_any_other_number_of_elements(
    values: list[object], count: int
) -> None:
    with pytest.raises(ExecutionError, match=f"exactly one element, got {count} elements"):
        apply_aggregate("single", INT, values)  # type: ignore[arg-type]


# --- apply: any / all ---------------------------------------------------------


@pytest.mark.parametrize(
    ("values", "expected_any", "expected_all"),
    [
        ([], False, True),
        ([True, True], True, True),
        ([False, False], False, False),
        ([False, True, False], True, False),
    ],
)
def test_any_all_apply(values: list[bool], expected_any: bool, expected_all: bool) -> None:
    assert apply_aggregate("any", BOOL, list(values)) is expected_any
    assert apply_aggregate("all", BOOL, list(values)) is expected_all


@pytest.mark.parametrize("op_name", ["any", "all"])
def test_any_all_apply_rejects_non_bool_at_runtime(op_name: str) -> None:
    with pytest.raises(AssertionError):
        apply_aggregate(op_name, BOOL, [1, 0])


# --- registry shape -----------------------------------------------------------


def test_registry_has_all_ops() -> None:
    aggregates = {
        name
        for name, function in language.LIST_FUNCTIONS.items()
        if isinstance(function, AggregateFunction)
    }
    assert aggregates == {"count", "single", "any", "all"}


def test_registry_op_names_match_keys() -> None:
    for key, op in language.LIST_FUNCTIONS.items():
        assert op.name == key


# --- apply: error values ------------------------------------------------------


def test_count_does_not_read_error_elements() -> None:
    assert aggregate("count").takes_error_elements
    assert apply_aggregate("count", INT, [1, ErrorValue("division by zero")]) == 2


@pytest.mark.parametrize(
    ("op_name", "values", "expected"),
    [
        ("any", [ErrorValue("e"), True], True),
        ("any", [False, ErrorValue("e")], ErrorValue("e")),
        ("all", [ErrorValue("e"), False], False),
        ("all", [True, ErrorValue("e")], ErrorValue("e")),
    ],
)
def test_any_all_join_error_elements_like_or_and(
    op_name: str, values: list[bool | ErrorValue], expected: bool | ErrorValue
) -> None:
    assert aggregate(op_name).takes_error_elements
    assert apply_aggregate(op_name, BOOL, list(values)) == expected
