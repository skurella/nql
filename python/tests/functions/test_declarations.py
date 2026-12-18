import pytest

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError, ExecutionError
from nql.exec.executor import Executor
from nql.functions import default_catalog
from nql.functions.catalog import FunctionCatalog
from nql.functions.declarations import (
    GroupFunction,
    ListFunction,
    ScalarAggregateFunction,
    ScalarFunction,
)
from nql.functions.default_catalog import FUNCTION_CATALOG
from nql.functions.signatures import (
    Default,
    Parameter,
    PassedBy,
    Signature,
    named_parameter,
    positional_parameter,
)
from nql.planner.lqp import LQPNode
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.types.cardinality import Alignment, CatalogEntry
from nql.types.default_catalog import FLOAT, INT
from nql.types.element import FieldDef, ListType, StructType
from nql.types.type import NqlType, cardinality_of, element_of
from nql.values import Value
from tests.functions.signature_lookup import positional


def _fold(values: list[Value]) -> Value:
    return None


def _negate(operand: Value) -> Value:
    return None


def _add(left: Value, right: Value) -> Value:
    return None


def test_an_aggregate_declaring_an_element_type_twice_is_rejected() -> None:
    with pytest.raises(AssertionError, match="declared twice"):
        ScalarAggregateFunction(
            "sum",
            signatures=(
                Signature(positional(operand=INT), INT, _fold),
                Signature(positional(operand=INT), FLOAT, _fold),
            ),
            optional_result=False,
            takes_error_elements=False,
        )


def test_an_aggregate_s_signature_names_its_parameter_as_the_aggregate_does() -> None:
    with pytest.raises(AssertionError, match="signature names"):
        ScalarAggregateFunction(
            "sum",
            signatures=(Signature(positional(element=INT), INT, _fold),),
            optional_result=False,
            takes_error_elements=False,
        )


def test_a_scalar_function_naming_the_parameters_of_signatures_differently_is_rejected() -> None:
    with pytest.raises(AssertionError, match="name them differently"):
        ScalarFunction(
            "+",
            signatures=(
                Signature(positional(left=INT, right=INT), INT, _add),
                Signature(positional(a=FLOAT, b=FLOAT), FLOAT, _add),
            ),
            takes_null_and_error_elements=False,
        )


def test_a_scalar_function_gives_the_parameters_of_its_signatures() -> None:
    function = ScalarFunction(
        "-",
        signatures=(
            Signature(positional(operand=INT), INT, _negate),
            Signature(positional(left=INT, right=INT), INT, _add),
            Signature(positional(left=FLOAT, right=FLOAT), FLOAT, _add),
        ),
        takes_null_and_error_elements=False,
    )
    assert function.signatures_parameters() == (
        (positional_parameter("operand", INT),),
        (positional_parameter("left", INT), positional_parameter("right", INT)),
        (positional_parameter("left", FLOAT), positional_parameter("right", FLOAT)),
    )


def test_a_list_function_gives_the_one_list_of_its_parameters() -> None:
    function = FUNCTION_CATALOG.function("group")
    assert function is not None
    assert function.signatures_parameters() == (GroupFunction.parameters,)


def _list_function_declaring(*parameters: Parameter[None]) -> type[ListFunction]:
    return type("Declared", (ListFunction,), {"parameters": parameters})


def test_a_list_function_declaring_a_parameter_name_twice_is_rejected() -> None:
    with pytest.raises(AssertionError, match="repeat a name"):
        _list_function_declaring(
            positional_parameter("input", None), positional_parameter("input", None)
        )


def test_a_list_function_declaring_a_positional_parameter_after_a_named_one_is_rejected() -> None:
    with pytest.raises(
        AssertionError, match="parameter 'input' is passed by position after one passed by name"
    ):
        _list_function_declaring(
            named_parameter("by", Default.ALL_FIELDS, "{status}"),
            positional_parameter("input", None),
        )


def test_a_list_function_declaring_a_named_parameter_without_a_default_is_rejected() -> None:
    with pytest.raises(AssertionError, match="passed by name and has no default"):
        _list_function_declaring(
            Parameter(name="by", type=None, passed_by=PassedBy.NAME, default=None, example=None)
        )


# --- ScalarFunction.build ----------------------------------------------------

_INT_CELL = NqlType(INT, optional=False)
_OPTIONAL_INT_CELL = NqlType(INT, optional=True)


def _pack(x: Value, y: Value, z: Value) -> Value:
    """Asymmetric in every position: each argument has its own weight."""
    assert isinstance(x, int | float)
    assert isinstance(y, int | float)
    assert isinstance(z, int | float)
    if z < 0:
        raise ExecutionError("negative units")
    return x * 100 + y * 10 + z


def _ints(*, optional: bool = False) -> NqlType:
    return NqlType(
        ListType(Alignment(CatalogEntry("ints")), _OPTIONAL_INT_CELL if optional else _INT_CELL),
        optional=False,
    )


def _pack_catalog() -> SchemaCatalog:
    catalog = SchemaCatalog()
    catalog.register("p", _INT_CELL, 1)
    catalog.register("q", _INT_CELL, 2)
    catalog.register("r", _INT_CELL, 3)
    catalog.register("f", NqlType(FLOAT, optional=False), 2.5)
    catalog.register("maybe", _OPTIONAL_INT_CELL, None)
    catalog.register("ps", _ints(), [4, 5, 6])
    catalog.register("qs", _ints(), [7, 8, 9])
    catalog.register("rs", _ints(), [0, 1, 2])
    catalog.register("maybes", _ints(optional=True), [4, None])
    row = StructType(
        fields=(FieldDef("a", _INT_CELL), FieldDef("vals", _ints()), FieldDef("c", _INT_CELL))
    )
    catalog.register(
        "rows",
        NqlType(
            ListType(Alignment(CatalogEntry("rows")), NqlType(row, optional=False)), optional=False
        ),
        [
            {"a": 1, "vals": [4, 5], "c": 2},
            {"a": 3, "vals": [], "c": 4},
            {"a": 5, "vals": [6], "c": 7},
        ],
    )
    return catalog


def _pack_functions() -> FunctionCatalog:
    pack = ScalarFunction(
        "pack",
        (
            Signature(positional(x=INT, y=INT, z=INT), INT, _pack),
            Signature(positional(x=FLOAT, y=FLOAT, z=FLOAT), FLOAT, _pack),
        ),
        takes_null_and_error_elements=False,
    )
    return FunctionCatalog({**default_catalog.SCALAR_FUNCTIONS, "pack": pack})


def _build(parser: Parser, query: str) -> tuple[SchemaCatalog, LQPNode]:
    catalog = _pack_catalog()
    return catalog, Builder(catalog, _pack_functions()).build(parser.parse(query))


def _run(parser: Parser, query: str) -> Value:
    catalog, root = _build(parser, query)
    return Executor(catalog).execute(root)


_LIFTED: list[tuple[str, Value]] = [
    ("pack(p, q, r)", 123),
    ("pack(ps, q, r)", [423, 523, 623]),
    ("pack(p, qs, r)", [173, 183, 193]),
    ("pack(p, q, rs)", [120, 121, 122]),
    ("pack(f, 1, 5)", 265.0),
    ("pack(ps, 0, 5.0)", [405.0, 505.0, 605.0]),
    ("rows.(pack(vals, a, c))", [[412, 512], [], [657]]),
    ("rows.(pack(a, vals, c))", [[142, 152], [], [567]]),
    ("rows.(pack(a, c, vals))", [[124, 125], [], [576]]),
    (
        "rows.{v: pack(vals, a, c), n: c}",
        [{"v": [412, 512], "n": 2}, {"v": [], "n": 4}, {"v": [657], "n": 7}],
    ),
    ("pack(maybes, 1, 3)", [413, None]),
]


@pytest.mark.parametrize(("query", "expected"), _LIFTED)
def test_a_scalar_function_of_three_arguments_lifts_the_values_to_the_list(
    parser: Parser, query: str, expected: Value
) -> None:
    assert _run(parser, query) == expected


_UNARY: list[tuple[str, Value]] = [
    ("rows.(vals.(-it))", [[-4, -5], [], [-6]]),
    ("rows.(-vals)", [[-4, -5], [], [-6]]),
    (
        "rows.{v: -vals, n: -a}",
        [{"v": [-4, -5], "n": -1}, {"v": [], "n": -3}, {"v": [-6], "n": -5}],
    ),
]


@pytest.mark.parametrize(("query", "expected"), _UNARY)
def test_a_unary_operator_under_a_nested_context(
    parser: Parser, query: str, expected: Value
) -> None:
    assert _run(parser, query) == expected


@pytest.mark.parametrize(
    "query",
    [
        "pack(ps, qs, r)",
        "pack(ps, q, rs)",
        "pack(p, qs, rs)",
        "pack(ps, qs, rs)",
        "rows.(pack(vals, vals, c))",
        "rows.(pack(vals, a, vals))",
        "rows.(pack(a, vals, vals))",
    ],
)
def test_a_scalar_function_of_three_arguments_rejects_two_lists(parser: Parser, query: str) -> None:
    with pytest.raises(
        AnnotationError,
        match=r"function 'pack' cannot be applied between two lists;"
        r" write it inside a value projection, e.g. items.\(count \* price\)",
    ):
        _run(parser, query)


@pytest.mark.parametrize(
    ("query", "depth"),
    [("pack(p, maybe, r)", 0), ("pack(maybes, 1, 3)", 1)],
)
def test_a_scalar_function_of_three_arguments_with_an_optional_argument_is_optional(
    parser: Parser, query: str, depth: int
) -> None:
    _, root = _build(parser, query)
    assert len(cardinality_of(root.output_type)) == depth
    assert element_of(root.output_type) == NqlType(INT, optional=True)


def test_a_scalar_function_of_three_arguments_with_a_null_argument_gives_null(
    parser: Parser,
) -> None:
    assert _run(parser, "pack(p, maybe, r)") is None


@pytest.mark.parametrize(
    ("query", "message"),
    [
        ("pack(p, q, -r)", "negative units"),
        ("pack(ps, q, 1 / 0)", "division by zero"),
        ("rows.(pack(vals, a, c - 10 * a))", "negative units"),
    ],
)
def test_a_scalar_function_of_three_arguments_gives_an_error_value_as_an_error(
    parser: Parser, query: str, message: str
) -> None:
    with pytest.raises(ExecutionError, match=message):
        _run(parser, query)
