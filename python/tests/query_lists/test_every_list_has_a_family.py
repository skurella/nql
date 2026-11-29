import importlib
import pkgutil

from tests import query_lists
from tests.corpus import query_lists as all_lists
from tests.corpus import snapshotted


def test_every_list_has_a_family() -> None:
    """Every list of tests/queries.py with snapshots is attached to exactly one
    module here, so a new list cannot go untested."""
    for module in pkgutil.iter_modules(query_lists.__path__):
        importlib.import_module(f"{query_lists.__name__}.{module.name}")
    assert sorted(query_lists.families) == sorted(filter(snapshotted, all_lists()))
