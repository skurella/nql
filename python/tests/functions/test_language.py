import pytest

from nql.functions import language
from nql.types.default_catalog import INT
from nql.types.element import BOOL
from nql.values import ErrorValue
from tests.functions.signature_lookup import declared_apply, declared_result

# --- signatures ------------------------------------------------------------------


@pytest.mark.parametrize("op_name", ["and", "or"])
def test_and_or_resolve_only_bools(op_name: str) -> None:
    op = language.BINARY_OPS[op_name]
    assert declared_result(op, BOOL, BOOL) == BOOL
    assert declared_result(op, BOOL, INT) is None


def test_not_resolves_only_bool() -> None:
    op = language.UNARY_OPS["not"]
    assert declared_result(op, BOOL) == BOOL
    assert declared_result(op, INT) is None


# --- apply: error values ------------------------------------------------------


@pytest.mark.parametrize(("op_name", "deciding"), [("and", False), ("or", True)])
def test_deciding_side_drops_error_on_either_side(op_name: str, deciding: bool) -> None:
    error = ErrorValue("division by zero")
    apply = declared_apply(language.BINARY_OPS[op_name], BOOL, BOOL)
    assert apply(deciding, error) is deciding
    assert apply(error, deciding) is deciding
    assert apply(not deciding, error) == error
    assert apply(error, not deciding) == error
    assert apply(None, error) == error


# --- registry shape -----------------------------------------------------------


def test_the_language_declares_only_its_keyword_operators() -> None:
    assert set(language.BINARY_OPS) == {"and", "or"}
    assert set(language.UNARY_OPS) == {"not"}
    for key, op in {**language.BINARY_OPS, **language.UNARY_OPS}.items():
        assert op.name == key
