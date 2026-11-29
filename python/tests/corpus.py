"""Every query of tests/queries.py with the catalog it runs on, for the tests
that run them all."""

from nql.catalog import SchemaCatalog
from nql.errors import NqlError
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from tests import queries
from tests.catalogs import build_university_catalog
from tests.queries import Queries


def families() -> dict[str, Queries]:
    """The families of tests/queries.py, by name."""
    return {name: value for name, value in vars(queries).items() if isinstance(value, Queries)}


def catalog_of(list_name: str) -> SchemaCatalog:
    """The catalog a list's queries run on; equivalences run on the university catalog."""
    family = families().get(list_name)
    return family.catalog() if family is not None else build_university_catalog()


def corpus() -> list[tuple[str, str]]:
    """(list name, query) for every query of every list; an equivalence
    list's pairs contribute each query once."""
    entries = [(name, source) for name, family in families().items() for source in family.queries]
    for name, pairs in vars(queries).items():
        if name.endswith("_EQUIVALENCES"):
            found: list[str] = []
            for pair in pairs:
                found.extend(source for source in pair if source not in found)
            entries.extend((name, source) for source in found)
    return entries


def corpus_that_builds() -> list[tuple[str, str]]:
    """The entries of `corpus()` whose query parses and builds."""

    parser = Parser()

    def builds(list_name: str, source: str) -> bool:
        try:
            Builder(catalog_of(list_name)).build(parser.parse(source))
        except NqlError:
            return False
        return True

    return [entry for entry in corpus() if builds(*entry)]
