import importlib
import pkgutil

from tests.corpus import families
from tests.planner import snapshot


def test_every_family_has_a_test() -> None:
    """Every family of tests/queries.py has exactly one snapshot test here, so
    a new family cannot go untested."""
    for module in pkgutil.iter_modules(snapshot.__path__):
        importlib.import_module(f"{snapshot.__name__}.{module.name}")
    assert snapshot.tested == set(families())
