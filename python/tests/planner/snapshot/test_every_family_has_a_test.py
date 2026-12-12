import importlib
import pkgutil

from tests.planner import snapshot
from tests.queries import CORPUS, Queries


def test_names_are_unique() -> None:
    """The playground snapshot and the corpus exporter key entries by name."""
    names = [entry.name for entry in CORPUS]
    assert len(names) == len(set(names)), f"names used twice: {sorted(set(names))}"


def test_every_family_has_a_test() -> None:
    """Every family of tests/queries.py has its snapshot test in
    test_<name>.py here, so a new family cannot go untested, and every module
    here tests a family."""
    modules = {
        module.name: importlib.import_module(f"{snapshot.__name__}.{module.name}")
        for module in pkgutil.iter_modules(snapshot.__path__)
    }
    del modules["test_every_family_has_a_test"]
    families = [entry for entry in CORPUS if isinstance(entry, Queries)]
    for family in families:
        module = modules.pop(f"test_{family.name}", None)
        assert module is not None, f"no module test_{family.name} for the family {family.name!r}"
        test = getattr(module, f"test_{family.name}", None)
        assert test is snapshot.tested[family], (
            f"test_{family.name} is not the snapshot test of the family {family.name!r}"
        )
    assert list(modules) == [], f"modules of no family: {list(modules)}"
