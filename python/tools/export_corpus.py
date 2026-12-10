"""Write rust/corpus/corpus.json: the test catalogs (types and values) and the
query families of tests/planner/snapshot/, for the Rust port. Run from
python/: `uv run python tools/export_corpus.py`."""

import importlib
import json
import math
import sys
from collections.abc import Callable
from pathlib import Path
from typing import Any

PYTHON_DIR = Path(__file__).resolve().parent.parent
REPO_DIR = PYTHON_DIR.parent
CORPUS_PATH = REPO_DIR / "rust" / "corpus" / "corpus.json"

sys.path.insert(0, str(PYTHON_DIR))


import tests.catalogs as catalogs  # noqa: E402
import tests.queries as queries  # noqa: E402
from nql.catalog import SchemaCatalog  # noqa: E402
from nql.types.cardinality import Alignment, CatalogEntry  # noqa: E402
from nql.types.element import PrimitiveType, StructType  # noqa: E402
from nql.types.type import NqlType  # noqa: E402
from nql.values import Value  # noqa: E402

SNAPSHOT_PACKAGE = "tests.planner.snapshot"
SNAPSHOT_DIR = PYTHON_DIR / "tests" / "planner" / "snapshot"

type CatalogBuilder = Callable[[], SchemaCatalog]


class TypeWriter:
    """Writes the types of one catalog. An alignment is written as its
    catalog entry's path; where a catalog holds several alignment objects
    with one path (tests/catalogs.py's casts catalog does), the second and
    later are written `path#2`, `path#3`, ..., so that the written name
    identifies the alignment object."""

    def __init__(self) -> None:
        self.names: dict[int, str] = {}
        self.kept: list[Alignment] = []  # keeps ids from being reused
        self.count_of_path: dict[str, int] = {}

    def alignment(self, alignment: Alignment) -> str:
        assert isinstance(alignment.origin, CatalogEntry), alignment.origin
        if id(alignment) not in self.names:
            path = alignment.origin.path
            count = self.count_of_path.get(path, 0) + 1
            self.count_of_path[path] = count
            self.names[id(alignment)] = path if count == 1 else f"{path}#{count}"
            self.kept.append(alignment)
        return self.names[id(alignment)]

    def type(self, nql_type: NqlType) -> dict[str, Any]:
        element: dict[str, Any]
        match nql_type.element:
            case PrimitiveType(name=name):
                element = {"primitive": name}
            case StructType(fields=fields):
                element = {
                    "struct": [{"name": f.name, "type": self.type(f.field_type)} for f in fields]
                }
        return {
            "element": element,
            "cardinality": [
                {"alignment": self.alignment(axis.alignment), "optional": axis.optional}
                for axis in nql_type.cardinality
            ],
            "optional": nql_type.optional,
        }


def value_json(value: Value) -> Any:
    """A value as JSON, a float marked as `{"float": x}`."""
    match value:
        case None | bool() | int() | str():
            return value
        case float():
            if math.isnan(value):
                return {"float": "nan"}
            if math.isinf(value):
                return {"float": "inf" if value > 0 else "-inf"}
            return {"float": value}
        case list():
            return [value_json(v) for v in value]
        case dict():
            return {k: value_json(v) for k, v in value.items()}
        case _:
            raise AssertionError(f"unexpected value {value!r}")


def catalog_json(catalog: SchemaCatalog) -> list[dict[str, Any]]:
    writer = TypeWriter()
    return [
        {
            "name": name,
            "type": writer.type(catalog.get_type(name)),
            "value": value_json(catalog.get_value(name)),
        }
        for name in catalog.names()
    ]


def catalog_builders() -> dict[str, CatalogBuilder]:
    builders: dict[str, CatalogBuilder] = {}
    for name, fn in vars(catalogs).items():
        if name.startswith("build_") and name.endswith("_catalog"):
            builders[name.removeprefix("build_").removesuffix("_catalog")] = fn
    return builders


def families(builders: dict[str, CatalogBuilder]) -> list[dict[str, Any]]:
    name_of = {fn: name for name, fn in builders.items()}
    variable_of = {
        id(v): name for name, v in vars(queries).items() if isinstance(v, queries.Queries)
    }
    result: list[dict[str, Any]] = []
    for path in sorted(SNAPSHOT_DIR.glob("test_*.py")):
        if path.stem == "test_every_family_has_a_test":
            continue
        module = importlib.import_module(f"{SNAPSHOT_PACKAGE}.{path.stem}")
        found: list[queries.Queries] = [
            v for v in vars(module).values() if isinstance(v, queries.Queries)
        ]
        assert len(found) == 1, (path.stem, found)
        family = found[0]
        result.append(
            {
                "test": path.stem,
                "name": variable_of[id(family)],
                "catalog": name_of[family.catalog],
                "queries": list(family.queries),
            }
        )
    return result


def equivalences() -> dict[str, Any]:
    result: dict[str, Any] = {}
    for name, value in sorted(vars(queries).items()):
        if name.endswith("_EQUIVALENCES") and isinstance(value, list):
            result[name] = json.loads(json.dumps(value))
    return result


def definition_order() -> list[str]:
    """The names of the families (their variables in tests/queries.py) and of
    the equivalence lists, in the order the module defines them: the order
    the playground snapshot test iterates `vars(queries)` in."""
    return [
        name
        for name, value in vars(queries).items()
        if isinstance(value, queries.Queries)
        or (name.endswith("_EQUIVALENCES") and isinstance(value, list))
    ]


def build_corpus() -> dict[str, Any]:
    sys.path.insert(0, str(REPO_DIR / "web" / "python"))
    builders = catalog_builders()
    catalog_map = {name: catalog_json(fn()) for name, fn in sorted(builders.items())}
    sample: Any = importlib.import_module("sample_catalog")
    catalog_map["sample"] = catalog_json(sample.make_catalog())
    return {
        "catalogs": catalog_map,
        "families": families(builders),
        "equivalences": equivalences(),
        "order": definition_order(),
    }


def corpus_text() -> str:
    return json.dumps(build_corpus(), indent=1, ensure_ascii=False) + "\n"


def main() -> None:
    CORPUS_PATH.parent.mkdir(parents=True, exist_ok=True)
    CORPUS_PATH.write_text(corpus_text(), encoding="utf-8")


if __name__ == "__main__":
    main()
