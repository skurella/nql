"""Every query of tests/queries.py with the catalog it runs on, for the tests
that run them all."""

from functools import cache

from nql.catalog import SchemaCatalog
from nql.errors import NqlError
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from tests import queries
from tests.catalogs import build_university_catalog
from tests.queries import Queries


def families() -> dict[str, Queries]:
    """The families of tests/queries.py, by name. Every other upper-case name
    there must be an equivalence list, so nothing in it goes unread."""
    found: dict[str, Queries] = {}
    for name, value in vars(queries).items():
        if isinstance(value, Queries):
            found[name] = value
        elif name.isupper():
            assert name.endswith("_EQUIVALENCES"), f"{name} is neither Queries nor equivalences"
    return found


def catalog_of(name: str) -> SchemaCatalog:
    """The catalog the queries of a family or equivalence list run on;
    equivalences run on the university catalog."""
    family = families().get(name)
    return family.catalog() if family is not None else build_university_catalog()


def corpus() -> list[tuple[str, str]]:
    """(family or equivalence list, query) for every query of tests/queries.py;
    an equivalence list's pairs contribute each query once."""
    entries = [(name, source) for name, family in families().items() for source in family.queries]
    for name, pairs in vars(queries).items():
        if name.endswith("_EQUIVALENCES"):
            found: list[str] = []
            for pair in pairs:
                found.extend(source for source in pair if source not in found)
            entries.extend((name, source) for source in found)
    return entries


@cache
def corpus_that_builds() -> list[tuple[str, str]]:
    """The entries of `corpus()` whose query builds. A query that crashes the
    builder is kept, so the crash fails a test instead of collection."""
    parser = Parser()

    def builds(name: str, source: str) -> bool:
        try:
            Builder(catalog_of(name)).build(parser.parse(source))
        except NqlError:
            return False
        except Exception:
            return True
        return True

    return [entry for entry in corpus() if builds(*entry)]
