from nql.exec.executor import Executor
from nql.functions import default_catalog
from nql.functions.catalog import FunctionCatalog
from nql.functions.declarations import AggregateFunction
from nql.functions.patterns import ListPattern
from nql.functions.signatures import Signature
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.types.default_catalog import INT
from nql.values import Value
from tests.catalogs import build_university_catalog
from tests.functions.signature_lookup import positional


def _apply_product(values: list[Value]) -> Value:
    product = 1
    for value in values:
        assert isinstance(value, int)
        product *= value
    return product


def test_a_function_from_the_builders_catalog_is_typed_built_and_run() -> None:
    """The executor uses the declaration the builder resolved, so a catalog
    passed to the builder is all a query needs."""
    product = AggregateFunction(
        "product",
        signatures=(Signature(positional(operand=ListPattern(INT)), INT, _apply_product),),
        takes_error_elements=False,
    )
    functions = FunctionCatalog(
        {**default_catalog.SCALAR_FUNCTIONS, **default_catalog.LIST_FUNCTIONS, "product": product}
    )
    catalog = build_university_catalog()
    query = Parser().parse("courses->{title, p: product(lectures->week)}")

    lqp_root = Builder(catalog, functions).build(query)

    assert Executor(catalog).execute(lqp_root) == [
        {"title": "Signals and Systems", "p": 6},
        {"title": "Information Theory", "p": 6},
        {"title": "VLSI Design", "p": 6},
    ]
