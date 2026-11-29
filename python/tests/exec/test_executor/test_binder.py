import pytest

from nql.catalog import SchemaCatalog
from nql.planner.parser import Parser
from tests.conftest import compile_query
from tests.queries import BINDER_EQUIVALENCES


@pytest.mark.parametrize(("binder", "it"), BINDER_EQUIVALENCES)
def test_binder_matches_it_form(
    binder: str, it: str, parser: Parser, catalog: SchemaCatalog
) -> None:
    assert compile_query(parser, binder, catalog) == compile_query(parser, it, catalog)
