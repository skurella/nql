"""A cast without a conversion, the `!` and the null check of a projection
step, makes the value `depth` levels in present: a null there is an error
value, and nulls at other levels stay."""

from nql.catalog import SchemaCatalog
from nql.planner import lqp
from nql.types.cardinality import Axis
from nql.types.default_catalog import INT
from nql.types.element import ElementType, FieldDef, StructType
from nql.types.type import NqlType, present_at, wrap
from nql.values import ErrorValue, Value
from tests.catalogs import table_alignment
from tests.exec.test_executor.raw_executor import RawExecutor

_A = Axis(table_alignment(), optional=False)
_B = Axis(table_alignment(), optional=False)
_OPTIONAL_A = Axis(_A.alignment, optional=True)
_OPTIONAL_B = Axis(_B.alignment, optional=True)
_STRUCT = StructType(fields=(FieldDef("f", NqlType(INT, optional=False)),))


def _check(
    kind: ElementType,
    axes: tuple[Axis, ...],
    value: Value,
    depth: int,
    *,
    optional: bool = True,
) -> Value:
    """`value`, of an element of `kind` at `axes`, with the value `depth`
    levels in made present. The element is optional unless `optional` is
    false."""
    catalog = SchemaCatalog()
    catalog.register("xs", wrap(NqlType(kind, optional=optional), axes), value)
    operand = lqp.ScanNode(output_type=catalog.get_type("xs"), key="xs")
    check = lqp.CastNode(
        output_type=present_at(operand.output_type, depth),
        operand=operand,
        depth=depth,
        conversion=None,
        cast_if=False,
    )
    return RawExecutor(catalog).raw_value(check)


def _null(type_text: str) -> ErrorValue:
    return ErrorValue(f"'{type_text}' is not optional, but found null")


def test_a_null_value_is_an_error_value_at_depth_0() -> None:
    assert _check(INT, (), None, 0) == _null("int")
    assert _check(INT, (), 5, 0) == 5


def test_each_null_element_is_an_error_value_in_lists_of_any_size() -> None:
    assert _check(INT, (_A,), [1, None, 3], 1) == [1, _null("int"), 3]
    assert _check(INT, (_A,), [None], 1) == [_null("int")]
    assert _check(INT, (_A,), [], 1) == []


def test_a_null_list_is_an_error_value_at_the_depth_of_an_optional_list() -> None:
    assert _check(INT, (_OPTIONAL_A,), None, 0, optional=False) == _null("list(int)")
    assert _check(INT, (_OPTIONAL_A,), [], 0, optional=False) == []
    assert _check(INT, (_OPTIONAL_A, _B), [[1], []], 0, optional=False) == [[1], []]
    assert _check(INT, (_OPTIONAL_A, _B), None, 0, optional=False) == _null("list(list(int))")


def test_a_null_list_inside_a_list_is_checked_at_its_depth() -> None:
    value: Value = [[1], None, []]
    assert _check(INT, (_A, _OPTIONAL_B), value, 1, optional=False) == [
        [1],
        _null("list(int)"),
        [],
    ]


def test_each_null_element_is_an_error_value_in_nested_lists_of_any_size() -> None:
    value: Value = [[1, None], [], [None], [3]]
    assert _check(INT, (_A, _B), value, 2) == [[1, _null("int")], [], [_null("int")], [3]]


def test_nulls_above_the_depth_stay_null() -> None:
    value: Value = [[None, 2], None, []]
    assert _check(INT, (_OPTIONAL_A, _B), value, 2) == [[_null("int"), 2], None, []]
    assert _check(INT, (_OPTIONAL_A, _B), None, 2) is None


def test_nulls_below_the_depth_stay_null() -> None:
    value: Value = [[1, None], None]
    assert _check(INT, (_OPTIONAL_A, _B), value, 0, optional=False) == [[1, None], None]


def test_an_error_value_stays() -> None:
    error = ErrorValue("division by zero")
    assert _check(INT, (_A,), [error, None], 1) == [error, _null("int")]
    assert _check(INT, (), error, 0) == error


def test_a_struct_element_is_checked() -> None:
    assert _check(_STRUCT, (_A,), [{"f": 1}, None], 1) == [{"f": 1}, _null("{f: int}")]
    assert _check(_STRUCT, (), None, 0) == _null("{f: int}")
