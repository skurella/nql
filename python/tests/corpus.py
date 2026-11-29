"""The queries of tests/queries.py, each with the name of the list it is in.

A list's name says how its queries end and which catalog they run on:
`OPTIONAL_` lists run on tests/optional_catalog.py, the others on
tests/catalog.py.
"""

from enum import Enum
from typing import cast

from nql.catalog import SchemaCatalog
from tests import queries


class Ending(Enum):
    """How every query of a list ends; the value labels the error in a snapshot."""

    RUNS = "runs"
    ANNOTATION_ERROR = "error"
    UNSUPPORTED = "unsupported"
    EXECUTION_ERROR = "execution error"


def ending(list_name: str) -> Ending:
    if list_name.endswith("UNSUPPORTED_QUERIES"):
        return Ending.UNSUPPORTED
    if list_name.endswith("ANNOTATION_ERROR_QUERIES"):
        return Ending.ANNOTATION_ERROR
    if list_name.endswith("EXECUTION_ERROR_QUERIES"):
        return Ending.EXECUTION_ERROR
    assert list_name.endswith(("_QUERIES", "_EQUIVALENCES")), list_name
    return Ending.RUNS


def catalog_for(
    list_name: str, catalog: SchemaCatalog, optional_catalog: SchemaCatalog
) -> SchemaCatalog:
    return optional_catalog if list_name.startswith("OPTIONAL_") else catalog


def query_lists() -> dict[str, list[str]]:
    """Every list in tests/queries.py; an equivalence list's pairs contribute
    each query once."""
    lists: dict[str, list[str]] = {}
    for name, entries in vars(queries).items():
        if not name.isupper():
            continue
        ending(name)  # every list's name must say how its queries end
        found: list[str] = []
        for entry in cast(list[str | tuple[str, str]], entries):
            if isinstance(entry, str):
                found.append(entry)
            else:
                found.extend(source for source in entry if source not in found)
        lists[name] = found
    return lists


def snapshotted(list_name: str) -> bool:
    """Whether a list's queries each have a snapshot (tests/test_queries.py);
    an equivalence list's queries are compared with each other instead."""
    return not list_name.endswith("_EQUIVALENCES")


def corpus(*endings: Ending) -> list[tuple[str, str]]:
    """(list name, query) for every query of the lists, or of the lists whose
    queries end in one of `endings`."""
    return [
        (name, source)
        for name, sources in query_lists().items()
        if not endings or ending(name) in endings
        for source in sources
    ]
