from nql.exec.executor import Executor
from nql.functions.builtins import BINARY_OPS, LIST_FUNCTIONS, UNARY_OPS
from nql.functions.catalog import FunctionCatalog
from nql.functions.declarations import AggregateFunction
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.types import default_catalog
from nql.types.default_catalog import INT
from nql.types.type import NqlType
from nql.values import Value
from tests.catalogs import build_university_catalog


def _apply_product(values: list[Value]) -> Value:
    product = 1
    for value in values:
        assert isinstance(value, int)
        product *= value
    return product


def _product_type(element: NqlType) -> NqlType | str:
    match element:
        # dotted name: a bare INT here would capture, not compare
        case NqlType(element=default_catalog.INT, cardinality=(), optional=False):
            return NqlType(INT, optional=False)
        case _:
            return "aggregate 'product' takes ints"


def test_a_function_from_the_builders_catalog_is_typed_built_and_run() -> None:
    """The executor uses the declaration the builder resolved, so a catalog
    passed to the builder is all a query needs."""
    product = AggregateFunction(
        "product",
        _product_type,
        _apply_product,
        takes_error_elements=False,
    )
    functions = FunctionCatalog({**LIST_FUNCTIONS, "product": product}, BINARY_OPS, UNARY_OPS)
    catalog = build_university_catalog()
    query = Parser().parse("courses.{title, p: product(lectures.week)}")

    lqp_root = Builder(catalog, functions).build(query)

    assert Executor(catalog).execute(lqp_root) == [
        {"title": "Signals and Systems", "p": 6},
        {"title": "Information Theory", "p": 6},
        {"title": "VLSI Design", "p": 6},
    ]
