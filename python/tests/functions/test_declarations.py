import pytest

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError, ExecutionError, UnsupportedError
from nql.exec.executor import Executor
from nql.functions import default_catalog
from nql.functions.catalog import FunctionCatalog
from nql.functions.declarations import (
    AggregateFunction,
    GroupFunction,
    ParametersListFunction,
    ScalarFunction,
)
from nql.functions.default_catalog import FUNCTION_CATALOG, LIST_FUNCTIONS
from nql.functions.patterns import ListPattern
from nql.functions.signatures import (
    Default,
    NoSignature,
    Parameter,
    PassedBy,
    Signature,
    SignatureChoice,
    choose_signature,
    named_parameter,
    positional_parameter,
)
from nql.planner.lqp import LQPNode
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.types.cardinality import Alignment, CatalogEntry
from nql.types.catalog import Conversion
from nql.types.default_catalog import FLOAT, INT, TEXT, DefaultTypeCatalog
from nql.types.element import FieldDef, ListType, PrimitiveType, StructType
from nql.types.type import NqlType, cardinality_of, element_of
from nql.values import Value
from tests.catalogs import build_optional_catalog, build_university_catalog
from tests.functions.signature_lookup import list_of, positional


def _fold(values: list[Value]) -> Value:
    return None


def _negate(operand: Value) -> Value:
    return None


def _add(left: Value, right: Value) -> Value:
    return None


def test_a_scalar_function_gives_the_parameters_of_each_of_its_signatures() -> None:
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
        positional(operand=INT),
        positional(left=INT, right=INT),
        positional(left=FLOAT, right=FLOAT),
    )


def test_a_list_function_gives_the_one_list_of_its_parameters() -> None:
    function = FUNCTION_CATALOG.function("group")
    assert function is not None
    assert function.signatures_parameters() == (GroupFunction.parameters,)


def _list_function_declaring(*parameters: Parameter[None]) -> type[ParametersListFunction]:
    return type("Declared", (ParametersListFunction,), {"parameters": parameters})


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
    ("rows->[pack(vals, a, c)]", [[412, 512], [], [657]]),
    ("rows->[pack(a, vals, c)]", [[142, 152], [], [567]]),
    ("rows->[pack(a, c, vals)]", [[124, 125], [], [576]]),
    (
        "rows->{v: pack(vals, a, c), n: c}",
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
    ("rows->[vals->(-it)]", [[-4, -5], [], [-6]]),
    ("rows->[-vals]", [[-4, -5], [], [-6]]),
    (
        "rows->{v: -vals, n: -a}",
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
        "rows->(pack(vals, vals, c))",
        "rows->(pack(vals, a, vals))",
        "rows->(pack(a, vals, vals))",
    ],
)
def test_a_scalar_function_of_three_arguments_rejects_two_lists(parser: Parser, query: str) -> None:
    with pytest.raises(
        AnnotationError,
        match=r"function 'pack' cannot be applied between two lists;"
        r" write it inside a value projection, e.g. items->\(count \* price\)",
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
        ("rows->(pack(vals, a, c - 10 * a))", "negative units"),
    ],
)
def test_a_scalar_function_of_three_arguments_gives_an_error_value_as_an_error(
    parser: Parser, query: str, message: str
) -> None:
    with pytest.raises(ExecutionError, match=message):
        _run(parser, query)


# --- AggregateFunction.build: the reason no signature matches ---------------------


def _error(parser: Parser, query: str, catalog: SchemaCatalog) -> str:
    """The message of the error the LQP builder raises for `query` on
    `catalog`."""
    with pytest.raises((AnnotationError, UnsupportedError)) as raised:
        Builder(catalog, FUNCTION_CATALOG).build(parser.parse(query))
    return str(raised.value)


_NOT_SUPPORTED = "aggregate '{}' not supported for this type"
_EACH_A_LIST = (
    "aggregate '{0}' takes a list of scalar elements, but each element here is a list;"
    " flatten first: {0}(flatten(...))"
)
_ELEMENTS_OPTIONAL = "aggregate '{}' takes a list of elements that are not optional"


@pytest.mark.parametrize(
    ("op_name", "query"),
    [
        ("sum", "sum(courses.lectures.title)"),
        ("min", "min(courses.lectures.title)"),
        ("max", "max(courses.lectures.title)"),
        ("avg", "avg(courses.lectures.title)"),
        ("any", "any(courses.lectures.week)"),
        ("all", "all(courses.lectures.week)"),
    ],
)
def test_a_call_of_the_wrong_element_type_says_not_supported(
    parser: Parser, op_name: str, query: str
) -> None:
    assert _error(parser, query, build_university_catalog()) == _NOT_SUPPORTED.format(op_name)


@pytest.mark.parametrize(
    ("op_name", "query"),
    [
        ("sum", "sum(courses.lectures.week)"),
        ("min", "min(courses.lectures.week)"),
        ("max", "max(courses.lectures.week)"),
        ("avg", "avg(courses.lectures.week)"),
        ("any", "any(courses.lectures.(week > 1))"),
        ("all", "all(courses.lectures.(week > 1))"),
    ],
)
def test_a_call_whose_elements_are_lists_says_to_flatten(
    parser: Parser, op_name: str, query: str
) -> None:
    assert _error(parser, query, build_university_catalog()) == _EACH_A_LIST.format(op_name)


@pytest.mark.parametrize(
    ("op_name", "query"),
    [
        ("sum", "sum(marks)"),
        ("min", "min(marks)"),
        ("max", "max(marks)"),
        ("avg", "avg(marks)"),
        ("any", "any(marks.(it > 6))"),
        ("all", "all(marks.(it > 6))"),
    ],
)
def test_a_call_whose_elements_are_optional_says_so(
    parser: Parser, op_name: str, query: str
) -> None:
    assert _error(parser, query, build_optional_catalog()) == _ELEMENTS_OPTIONAL.format(op_name)


def _identity(value: Value) -> Value:
    return value


def test_a_tie_between_signatures_is_ambiguous(parser: Parser) -> None:
    """With `int -> float` and `int -> decimal` both implicit,
    `avg` of ints matches the float and the decimal signature alike."""
    decimal = PrimitiveType("decimal")
    type_catalog = DefaultTypeCatalog(
        primitives=(INT, FLOAT, TEXT, decimal),
        conversions=(
            Conversion(INT, FLOAT, implicit=True, apply=_identity),
            Conversion(INT, decimal, implicit=True, apply=_identity),
        ),
    )
    avg = AggregateFunction(
        "avg",
        signatures=(
            Signature(positional(operand=ListPattern(FLOAT)), FLOAT, _fold),
            Signature(positional(operand=ListPattern(decimal)), decimal, _fold),
        ),
        takes_error_elements=False,
    )
    ints = (list_of(INT),)
    assert choose_signature(avg.signatures, ints, type_catalog) is NoSignature.TIE
    # An exact decimal resolves despite the tie: it needs no conversion.
    decimals = (list_of(decimal),)
    match choose_signature(avg.signatures, decimals, type_catalog):
        case SignatureChoice(signature=signature):
            assert signature.result == NqlType(decimal, optional=False)
        case other:
            raise AssertionError(other)
    catalog = SchemaCatalog()
    catalog.register("ints", list_of(INT), [1, 2])
    functions = FunctionCatalog({**LIST_FUNCTIONS, "avg": avg})
    with pytest.raises(AnnotationError) as raised:
        Builder(catalog, functions, type_catalog).build(parser.parse("avg(ints)"))
    assert str(raised.value) == (
        "aggregate 'avg' is ambiguous for this type:"
        " several signatures need the same number of conversions"
    )
