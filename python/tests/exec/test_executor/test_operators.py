"""An operator applies pointwise to the elements of its operands, which share
their axes. Above the elements, an error value in place of a list gives that
error, otherwise a null list gives null. At the elements, an operator that
does not take null and error elements gives the error value of an element
that is one, otherwise null for a null element; `and` and `or` take them
(`null or true` is `true`)."""

import pytest

from nql.catalog import SchemaCatalog
from nql.functions.default_catalog import SCALAR_FUNCTIONS
from nql.planner import lqp
from nql.types.cardinality import Axis
from nql.types.default_catalog import INT
from nql.types.element import BOOL, PrimitiveType
from nql.types.type import NqlType, wrap
from nql.values import ErrorValue, Value
from tests.catalogs import table_alignment
from tests.exec.test_executor.raw_executor import RawExecutor
from tests.functions.signature_lookup import call_signature

# Axes whose lists may be null.
_AXES = tuple(Axis(table_alignment(), optional=True) for _ in range(2))
_ERROR = ErrorValue("e")
_OTHER_ERROR = ErrorValue("other")

# The element type each operator is applied to here.
_ELEMENTS: dict[str, PrimitiveType] = {
    "+": INT,
    "//": INT,
    "-": INT,
    "and": BOOL,
    "or": BOOL,
    "not": BOOL,
}


def _operand_type(name: str, depth: int) -> NqlType:
    """The type of an operand of `name` at `depth` axes, null allowed at
    every level."""
    return wrap(NqlType(_ELEMENTS[name], optional=True), _AXES[:depth])


def _binary(name: str, depth: int, left: Value, right: Value) -> Value:
    """`left name right`, where the operands have `depth` axes."""
    element = _ELEMENTS[name]
    operator = SCALAR_FUNCTIONS[name]
    operand = NqlType(element, optional=False)
    signature = call_signature(operator.signatures, operand, operand)
    operand_type = _operand_type(name, depth)
    catalog = SchemaCatalog()
    catalog.register("left", operand_type, left)
    catalog.register("right", operand_type, right)
    node = lqp.FunctionNode(
        output_type=wrap(NqlType(signature.result.kind, optional=True), _AXES[:depth]),
        signature=signature,
        arguments=(
            lqp.ScanNode(output_type=operand_type, key="left"),
            lqp.ScanNode(output_type=operand_type, key="right"),
        ),
    )
    return RawExecutor(catalog).raw_value(node)


def _unary(name: str, depth: int, operand: Value) -> Value:
    """`name operand`, where the operand has `depth` axes."""
    element = _ELEMENTS[name]
    operator = SCALAR_FUNCTIONS[name]
    signature = call_signature(operator.signatures, NqlType(element, optional=False))
    operand_type = _operand_type(name, depth)
    catalog = SchemaCatalog()
    catalog.register("operand", operand_type, operand)
    node = lqp.FunctionNode(
        output_type=wrap(NqlType(signature.result.kind, optional=True), _AXES[:depth]),
        signature=signature,
        arguments=(lqp.ScanNode(output_type=operand_type, key="operand"),),
    )
    return RawExecutor(catalog).raw_value(node)


@pytest.mark.parametrize(
    ("name", "depth", "left", "right", "expected"),
    [
        # One value per side.
        ("+", 0, None, 1, None),
        ("+", 0, None, _ERROR, _ERROR),
        ("+", 0, _ERROR, None, _ERROR),
        ("+", 0, _ERROR, _OTHER_ERROR, _ERROR),
        ("or", 0, None, True, True),
        ("or", 0, True, None, True),
        ("or", 0, None, False, None),
        ("or", 0, _ERROR, True, True),
        ("and", 0, _ERROR, False, False),
        # A list on each side.
        ("or", 1, None, [True], None),
        ("or", 1, _ERROR, [True], _ERROR),
        ("or", 1, None, _ERROR, _ERROR),
        ("+", 1, None, _ERROR, _ERROR),
        ("+", 1, [], [], []),
        (
            "or",
            1,
            [True, _ERROR, None, None, _ERROR],
            [_ERROR, _ERROR, True, False, None],
            [True, _ERROR, True, None, _ERROR],
        ),
        ("//", 1, [1, 1], [1, 0], [1, ErrorValue("division by zero")]),
        # Lists of lists: a null element and a null inner list differ.
        ("or", 2, [[None], None], [[True], [True]], [[True], None]),
        ("or", 2, [_ERROR, [False]], [[True], [True]], [_ERROR, [True]]),
        ("or", 2, [None, [True]], [_ERROR, [None]], [_ERROR, [True]]),
        ("+", 2, [None], [_ERROR], [_ERROR]),
        (
            "and",
            2,
            [[False], None, [], [None]],
            [[_ERROR], [True], [], [True]],
            [[False], None, [], [None]],
        ),
        (
            "+",
            2,
            [[1, None, _ERROR], None, [], _ERROR],
            [[1, _ERROR, None], [2], [], [3]],
            [[2, _ERROR, _ERROR], None, [], _ERROR],
        ),
    ],
)
def test_a_binary_operator_applies_to_each_element(
    name: str, depth: int, left: Value, right: Value, expected: Value
) -> None:
    assert _binary(name, depth, left, right) == expected


@pytest.mark.parametrize(
    ("name", "depth", "operand", "expected"),
    [
        ("not", 0, _ERROR, _ERROR),
        ("not", 0, None, None),
        ("not", 1, None, None),
        ("-", 1, [1, None, _ERROR], [-1, None, _ERROR]),
        ("-", 2, [[1], _ERROR, None, []], [[-1], _ERROR, None, []]),
        ("not", 2, [[True], [], [None, False]], [[False], [], [None, True]]),
    ],
)
def test_a_unary_operator_applies_to_each_element(
    name: str, depth: int, operand: Value, expected: Value
) -> None:
    assert _unary(name, depth, operand) == expected
