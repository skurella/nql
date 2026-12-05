from nql.exec.executor import _restore_null  # pyright: ignore[reportPrivateUsage]
from nql.values import ErrorValue, Value

FAILED = ErrorValue("division by zero")


def test_a_null_mask_drops_the_value_and_its_error() -> None:
    assert _restore_null(FAILED, None, 0) is None
    assert _restore_null([1, FAILED, 3], [[0], None, [2]], 1) == [1, None, 3]


def test_an_error_in_the_mask_wins() -> None:
    assert _restore_null(5, FAILED, 0) is FAILED
    assert _restore_null([1, 2], [[0], FAILED], 1) == [1, FAILED]


def test_a_failed_value_in_a_present_row_stays() -> None:
    assert _restore_null([1, FAILED], [[0], [1]], 1) == [1, FAILED]


def test_a_value_that_failed_as_a_whole_stays_where_the_mask_is_a_list() -> None:
    assert _restore_null(FAILED, [[0], None], 1) is FAILED


def test_rows_at_depth_two() -> None:
    mask: Value = [[[0], None], None, [None]]
    value: Value = [[10, FAILED], [20, 30], [FAILED]]
    assert _restore_null(value, mask, 2) == [[10, None], None, [None]]
