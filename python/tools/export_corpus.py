"""Write rust/corpus/corpus.json: the test catalogs (types and values) and the
query families and equivalence lists of tests/queries.py, for the Rust port. Run from
python/: `uv run python tools/export_corpus.py`."""

import importlib
import json
import math
import sys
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
from nql.types.element import ListType, PrimitiveType, StructType  # noqa: E402
from nql.types.type import NqlType  # noqa: E402
from nql.values import Value  # noqa: E402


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
        kind: dict[str, Any]
        match nql_type.kind:
            case PrimitiveType(name=name):
                kind = {"primitive": name}
            case StructType(fields=fields):
                kind = {
                    "struct": [{"name": f.name, "type": self.type(f.field_type)} for f in fields]
                }
            case ListType(alignment=alignment, item=item):
                kind = {"list": {"alignment": self.alignment(alignment), "item": self.type(item)}}
        return {"kind": kind, "optional": nql_type.optional}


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


def families() -> list[dict[str, Any]]:
    return [
        {
            "test": f"test_{entry.name}",
            "name": entry.name,
            "catalog": entry.catalog.name,
            "queries": list(entry.queries),
        }
        for entry in queries.CORPUS
        if isinstance(entry, queries.Queries)
    ]


def equivalence_lists() -> list[queries.Equivalences]:
    return [entry for entry in queries.CORPUS if isinstance(entry, queries.Equivalences)]


def build_corpus() -> dict[str, Any]:
    sys.path.insert(0, str(REPO_DIR / "web" / "python"))
    catalog_map = {
        name: catalog_json(catalog.build()) for name, catalog in sorted(catalogs.CATALOGS.items())
    }
    sample: Any = importlib.import_module("sample_catalog")
    catalog_map["sample"] = catalog_json(sample.make_catalog())
    return {
        "catalogs": catalog_map,
        "families": families(),
        "equivalences": {
            entry.name: [list(pair) for pair in entry.pairs] for entry in equivalence_lists()
        },
        "equivalence_catalogs": {entry.name: entry.catalog.name for entry in equivalence_lists()},
        # The order tests/queries.py defines them in, which the playground
        # snapshot test follows.
        "order": [entry.name for entry in queries.CORPUS],
    }


def corpus_text() -> str:
    return json.dumps(build_corpus(), indent=1, ensure_ascii=False) + "\n"


def main() -> None:
    CORPUS_PATH.parent.mkdir(parents=True, exist_ok=True)
    CORPUS_PATH.write_text(corpus_text(), encoding="utf-8")


if __name__ == "__main__":
    main()
