import pytest

from nql.errors import ExecutionError
from nql.functions import default_catalog, language
from nql.functions.declarations import AggregateFunction, ScalarAggregateFunction
from nql.functions.default_catalog import FUNCTION_CATALOG
from nql.functions.kernels import AggregateSignature
from nql.functions.signatures import Signature
from nql.types.cardinality import Axis
from nql.types.catalog import Conversion
from nql.types.default_catalog import FLOAT, INT, TEXT, TIMESTAMP, TYPE_CATALOG, DefaultTypeCatalog
from nql.types.element import BOOL, ElementType, PrimitiveType, StructType
from nql.types.type import NqlType
from nql.values import ErrorValue, Value
from tests.catalogs import table_alignment

NON_NUMERIC_ELEMENTS: list[ElementType] = [
    TEXT,
    BOOL,
    TIMESTAMP,
    StructType(fields=()),
]


def _aggregate(name: str) -> AggregateFunction:
    """The default function catalog's aggregate called `name`."""
    function = FUNCTION_CATALOG.function(name)
    assert isinstance(function, AggregateFunction)
    return function


def _one(element: ElementType, *, optional: bool = False) -> NqlType:
    """The type of one element that is a single value."""
    return NqlType(element, optional=optional)


def _result(op_name: str, element: NqlType) -> NqlType | str:
    """The result type of `op_name`'s signature for `element`, or why
    there is none."""
    match _aggregate(op_name).signature_for(element, TYPE_CATALOG):
        case AggregateSignature(result=result):
            return result
        case str(message):
            return message


def _apply(op_name: str, element: ElementType, values: list[Value]) -> Value:
    """`op_name` applied to `values`, through the signature it declares for
    `element`."""
    match _aggregate(op_name).signature_for(_one(element), TYPE_CATALOG):
        case AggregateSignature(apply=apply):
            return apply(values)
        case str(message):
            raise AssertionError(message)


# --- signature_for: count ---------------------------------------------------------


@pytest.mark.parametrize("element", [INT, FLOAT, *NON_NUMERIC_ELEMENTS])
def test_count_gives_int_for_any_element(element: ElementType) -> None:
    int_type = NqlType(INT, optional=False)
    assert _result("count", _one(element)) == int_type
    assert _result("count", _one(element, optional=True)) == int_type
    assert (
        _result(
            "count", NqlType(element, (Axis(table_alignment(), optional=False),), optional=False)
        )
        == int_type
    )


# --- signature_for: sum / min / max -----------------------------------------------


def test_sum_preserves_the_numeric_kind() -> None:
    assert _result("sum", _one(INT)) == NqlType(INT, optional=False)
    assert _result("sum", _one(FLOAT)) == NqlType(FLOAT, optional=False)


@pytest.mark.parametrize("op_name", ["min", "max"])
def test_min_max_preserve_the_numeric_kind_and_are_optional(op_name: str) -> None:
    assert _result(op_name, _one(INT)) == NqlType(INT, optional=True)
    assert _result(op_name, _one(FLOAT)) == NqlType(FLOAT, optional=True)


@pytest.mark.parametrize("op_name", ["sum", "min", "max", "avg"])
@pytest.mark.parametrize("element", NON_NUMERIC_ELEMENTS)
def test_numeric_aggregates_reject_non_numeric(op_name: str, element: ElementType) -> None:
    assert _result(op_name, _one(element)) == f"aggregate '{op_name}' not supported for this type"


# --- signature_for: avg -----------------------------------------------------------


@pytest.mark.parametrize("element", [INT, FLOAT])
def test_avg_gives_an_optional_float(element: ElementType) -> None:
    assert _result("avg", _one(element)) == NqlType(FLOAT, optional=True)


# --- signature_for: implicit casts ---------------------------------------------------


def test_avg_of_ints_takes_them_as_floats() -> None:
    match _aggregate("avg").signature_for(_one(INT), TYPE_CATALOG):
        case AggregateSignature(element=element, result=result):
            assert element == _one(FLOAT)
            assert result == _one(FLOAT, optional=True)
        case other:
            raise AssertionError(other)


def test_sum_of_ints_takes_them_as_ints() -> None:
    match _aggregate("sum").signature_for(_one(INT), TYPE_CATALOG):
        case AggregateSignature(element=element):
            assert element == _one(INT)
        case other:
            raise AssertionError(other)


def test_count_takes_its_element_as_it_is() -> None:
    match _aggregate("count").signature_for(_one(INT, optional=True), TYPE_CATALOG):
        case AggregateSignature(element=element):
            assert element == _one(INT, optional=True)
        case other:
            raise AssertionError(other)


def test_signature_for_keeps_the_element_checks() -> None:
    a_list = NqlType(INT, (Axis(table_alignment(), optional=False),), optional=False)
    assert "takes a list of scalar elements" in str(
        _aggregate("avg").signature_for(a_list, TYPE_CATALOG)
    )
    assert _aggregate("avg").signature_for(_one(INT, optional=True), TYPE_CATALOG) == (
        "aggregate 'avg' takes a list of elements that are not optional"
    )
    assert _aggregate("avg").signature_for(_one(TEXT), TYPE_CATALOG) == (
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
    assert avg.signature_for(_one(INT), type_catalog) == (
        "aggregate 'avg' is ambiguous for this type:"
        " several signatures need the same number of conversions"
    )
    match avg.signature_for(_one(decimal), type_catalog):
        case AggregateSignature(element=element):
            assert element == _one(decimal)
        case other:
            raise AssertionError(other)


def _identity_fold(values: list[Value]) -> Value:
    return None


# --- signature_for: any / all -----------------------------------------------------


@pytest.mark.parametrize("op_name", ["any", "all"])
def test_any_all_give_bool(op_name: str) -> None:
    assert _result(op_name, _one(BOOL)) == NqlType(BOOL, optional=False)


@pytest.mark.parametrize("op_name", ["any", "all"])
@pytest.mark.parametrize("element", [INT, FLOAT, TEXT, TIMESTAMP, StructType(fields=())])
def test_any_all_reject_non_bool(op_name: str, element: ElementType) -> None:
    assert _result(op_name, _one(element)) == f"aggregate '{op_name}' not supported for this type"


# --- signature_for: single -----------------------------------------------------------


@pytest.mark.parametrize("element", [INT, FLOAT, *NON_NUMERIC_ELEMENTS])
def test_single_gives_its_element_type(element: ElementType) -> None:
    assert _result("single", _one(element)) == _one(element)
    assert _result("single", _one(element, optional=True)) == _one(element, optional=True)


def test_single_gives_a_list_element_as_it_is() -> None:
    lists = NqlType(INT, (Axis(table_alignment(), optional=True),), optional=False)
    assert _result("single", lists) == lists


# --- signature_for: elements only count and single take ------------------------------


@pytest.mark.parametrize("op_name", ["sum", "min", "max", "avg", "any", "all"])
def test_scalar_aggregates_reject_lists_and_optional_elements(op_name: str) -> None:
    element = BOOL if op_name in ("any", "all") else INT
    a_list = NqlType(element, (Axis(table_alignment(), optional=False),), optional=False)
    assert "takes a list of scalar elements" in str(_result(op_name, a_list))
    assert _result(op_name, _one(element, optional=True)) == (
        f"aggregate '{op_name}' takes a list of elements that are not optional"
    )


# --- apply: count -------------------------------------------------------------


def test_count_apply_zero_for_empty() -> None:
    assert _apply("count", INT, []) == 0


def test_count_apply_counts_struct_rows() -> None:
    assert _apply("count", StructType(fields=()), [{"a": 1}, {"a": 2}, {"a": 3}]) == 3


def test_count_apply_counts_scalar_rows() -> None:
    assert _apply("count", INT, [10, 20, 30]) == 3


# --- apply: single --------------------------------------------------------------


@pytest.mark.parametrize("element", [7, None, ErrorValue("boom"), [1, 2], {"a": 1}])
def test_single_apply_gives_its_one_element_as_is(element: object) -> None:
    assert _apply("single", INT, [element]) == element  # type: ignore[list-item]


@pytest.mark.parametrize(("values", "count"), [([], 0), ([1, 2], 2), ([1, ErrorValue("x")], 2)])
def test_single_apply_rejects_any_other_number_of_elements(
    values: list[object], count: int
) -> None:
    with pytest.raises(ExecutionError, match=f"exactly one element, got {count} elements"):
        _apply("single", INT, values)  # type: ignore[arg-type]


# --- apply: sum ---------------------------------------------------------------


def test_sum_apply_zero_for_empty() -> None:
    int_zero = _apply("sum", INT, [])
    assert int_zero == 0
    assert type(int_zero) is int
    float_zero = _apply("sum", FLOAT, [])
    assert float_zero == 0.0
    assert type(float_zero) is float


def test_sum_apply_int_column() -> None:
    assert _apply("sum", INT, [1, 2, 3]) == 6


def test_sum_apply_float_column() -> None:
    assert _apply("sum", FLOAT, [1.5, 2.5, 1.0]) == 5.0


def test_sum_apply_rejects_bool_at_runtime() -> None:
    with pytest.raises(AssertionError):
        _apply("sum", INT, [True, False, True])


# --- apply: min / max ---------------------------------------------------------


def test_min_apply_int() -> None:
    assert _apply("min", INT, [5, 2, 8, 1, 4]) == 1


def test_max_apply_int() -> None:
    assert _apply("max", INT, [5, 2, 8, 1, 4]) == 8


def test_min_apply_float() -> None:
    assert _apply("min", FLOAT, [3.14, 2.71, 1.41]) == 1.41


def test_max_apply_float() -> None:
    assert _apply("max", FLOAT, [3.14, 2.71, 1.41]) == 3.14


@pytest.mark.parametrize("op_name", ["min", "max"])
def test_min_max_apply_gives_null_on_empty(op_name: str) -> None:
    assert _apply(op_name, INT, []) is None


@pytest.mark.parametrize("op_name", ["min", "max"])
def test_min_max_apply_rejects_bool_at_runtime(op_name: str) -> None:
    with pytest.raises(AssertionError):
        _apply(op_name, INT, [True, False])


# --- apply: avg ---------------------------------------------------------------


def test_avg_apply_float_column() -> None:
    assert _apply("avg", FLOAT, [1.0, 2.0, 4.0]) == 7.0 / 3.0


def test_avg_apply_gives_null_on_empty() -> None:
    assert _apply("avg", FLOAT, []) is None


def test_avg_apply_rejects_ints_at_runtime() -> None:
    """`avg` of ints is cast to floats first, so an int reaching it is a bug."""
    with pytest.raises(AssertionError, match="1 is not a value of float"):
        _apply("avg", FLOAT, [1, 2])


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
    assert _apply("any", BOOL, list(values)) is expected_any
    assert _apply("all", BOOL, list(values)) is expected_all


@pytest.mark.parametrize("op_name", ["any", "all"])
def test_any_all_apply_rejects_non_bool_at_runtime(op_name: str) -> None:
    with pytest.raises(AssertionError):
        _apply(op_name, BOOL, [1, 0])


# --- registry shape -----------------------------------------------------------

# The list functions the default function catalog holds.
LIST_FUNCTIONS = {**language.LIST_FUNCTIONS, **default_catalog.LIST_FUNCTIONS}


def test_registry_has_all_ops() -> None:
    aggregates = {
        name for name, function in LIST_FUNCTIONS.items() if isinstance(function, AggregateFunction)
    }
    assert aggregates == {"count", "single", "sum", "min", "max", "avg", "any", "all"}


def test_registry_op_names_match_keys() -> None:
    for key, op in LIST_FUNCTIONS.items():
        assert op.name == key


# --- apply: error values ------------------------------------------------------


def test_count_does_not_read_error_elements() -> None:
    assert _aggregate("count").takes_error_elements
    assert _apply("count", INT, [1, ErrorValue("division by zero")]) == 2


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
    assert _aggregate(op_name).takes_error_elements
    assert _apply(op_name, BOOL, list(values)) == expected


@pytest.mark.parametrize("op_name", ["sum", "min", "max", "avg"])
def test_other_aggregates_do_not_take_error_elements(op_name: str) -> None:
    assert not _aggregate(op_name).takes_error_elements
