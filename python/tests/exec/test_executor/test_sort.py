"""`sort` reorders the elements on the axis past its context, stably, once
per row of the context; a key that holds an error value fails that row's
list only."""

from typing import Any

from nql.exec.executor import _sort  # pyright: ignore[reportPrivateUsage]
from nql.values import ErrorValue, Value

_ERROR = ErrorValue("e")


def _by_value(value: Value) -> Any:
    return value


def _by_k(value: Value) -> Any:
    assert isinstance(value, dict)
    return value["k"]


def test_ties_keep_their_order() -> None:
    rows: Value = ["a", "b", "c", "d"]
    keys: Value = [2, 1, 2, 1]
    assert _sort(rows, keys, _by_value, 0) == ["b", "d", "a", "c"]


def test_each_row_of_the_context_is_sorted_on_its_own() -> None:
    rows: Value = [["x", "y", "z"], [], ["v"]]
    keys: Value = [[3, 1, 2], [], [0]]
    assert _sort(rows, keys, _by_value, 1) == [["y", "z", "x"], [], ["v"]]


def test_a_key_holding_an_error_fails_its_row_only() -> None:
    rows: Value = [["x", "y"], ["v", "w"]]
    keys: Value = [[{"k": _ERROR}, {"k": 1}], [{"k": 2}, {"k": 1}]]
    assert _sort(rows, keys, _by_k, 1) == [_ERROR, ["w", "v"]]


def test_an_element_that_is_an_error_value_moves_like_any_other() -> None:
    rows: Value = ["a", _ERROR]
    keys: Value = [2, 1]
    assert _sort(rows, keys, _by_value, 0) == [_ERROR, "a"]


def test_elements_that_are_lists_move_whole() -> None:
    rows: Value = [[1, 2], [], [3]]
    keys: Value = [2, 0, 1]
    assert _sort(rows, keys, _by_value, 0) == [[], [3], [1, 2]]
