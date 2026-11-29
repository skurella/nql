import importlib
import pkgutil

from tests import queries
from tests.planner import snapshot
from tests.queries import Queries


def test_every_family_has_a_test() -> None:
    """Every family of tests/queries.py has exactly one snapshot test here, so
    a new family cannot go untested; every other upper-case name there is an
    equivalence list, which its comparing test in tests/exec reads."""
    for module in pkgutil.iter_modules(snapshot.__path__):
        importlib.import_module(f"{snapshot.__name__}.{module.name}")
    families = {name for name, value in vars(queries).items() if isinstance(value, Queries)}
    assert snapshot.tested == families
    others = {name for name in vars(queries) if name.isupper()} - families
    assert all(name.endswith("_EQUIVALENCES") for name in others), others
