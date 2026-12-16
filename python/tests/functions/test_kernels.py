import pytest

from nql.functions.default_catalog import SCALAR_FUNCTIONS
from nql.functions.kernels import ScalarSignature
from nql.types.default_catalog import INT
from nql.types.type import NqlType
from nql.values import Value

_INT = NqlType(INT, optional=False)


def _add(a: Value, b: Value) -> Value:
    return None


def test_a_scalar_signature_names_each_parameter() -> None:
    with pytest.raises(AssertionError, match="parameter names"):
        ScalarSignature(
            declared_by=SCALAR_FUNCTIONS["+"],
            parameters=(_INT, _INT),
            result=_INT,
            apply=_add,
            parameter_names=("left",),
        )


def test_a_scalar_signature_names_each_parameter_once() -> None:
    with pytest.raises(AssertionError, match="repeat a name"):
        ScalarSignature(
            declared_by=SCALAR_FUNCTIONS["+"],
            parameters=(_INT, _INT),
            result=_INT,
            apply=_add,
            parameter_names=("left", "left"),
        )
