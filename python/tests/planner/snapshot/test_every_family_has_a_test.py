import importlib
import pkgutil

from tests.planner import snapshot
from tests.queries import FAMILIES


def test_every_family_has_a_test() -> None:
    """Every family of tests/queries.py has a snapshot test here, so a new
    family cannot go untested."""
    for module in pkgutil.iter_modules(snapshot.__path__):
        importlib.import_module(f"{snapshot.__name__}.{module.name}")
    untested = [family.queries[0] for family in FAMILIES if family not in snapshot.tested]
    assert untested == [], f"no snapshot test for the families of {untested}"
