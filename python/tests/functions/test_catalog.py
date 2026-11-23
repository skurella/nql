from nql.exec.executor import Executor
from nql.functions.builtins import BINARY_OPS, LIST_FUNCTIONS, UNARY_OPS
from nql.functions.catalog import FunctionCatalog
from nql.functions.declarations import AggregateFunction
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.types import ElementType, IntType
from nql.values import Value
from tests.catalog import build_catalog_alignments, build_test_catalog


def _apply_product(values: list[Value]) -> Value:
    product = 1
    for value in values:
        assert isinstance(value, int)
        product *= value
    return product


def _resolve_product(element_type: ElementType) -> ElementType | None:
    return IntType() if isinstance(element_type, IntType) else None


def test_a_function_from_the_builders_catalog_is_typed_built_and_run() -> None:
    """The executor uses the declaration the builder resolved, so a catalog
    passed to the builder is all a query needs."""
    product = AggregateFunction(
        "product",
        _resolve_product,
        _apply_product,
        accepts_lists=False,
        accepts_optional_elements=False,
        optional_result=False,
    )
    functions = FunctionCatalog({**LIST_FUNCTIONS, "product": product}, BINARY_OPS, UNARY_OPS)
    catalog = build_test_catalog(build_catalog_alignments())
    query = Parser().parse("courses.{title, p: product(lectures.week)}")

    lqp_root = Builder(catalog, functions).build(query)

    assert Executor(catalog).execute(lqp_root) == [
        {"title": "Signals and Systems", "p": 6},
        {"title": "Information Theory", "p": 6},
        {"title": "VLSI Design", "p": 6},
    ]
