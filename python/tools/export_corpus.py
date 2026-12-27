"""Write the test corpus, the catalogs it runs on and the playground's sample
catalog to `rust/corpus/corpus.json`, which the Rust port reads.

The file holds one object:

- `catalogs`, by name: those of `tests.catalogs.CATALOGS`, in its order, then
  `sample`, the playground's. Each has `alignments` and `entries`.
  - `entries`, in registration order: `{"name", "type", "value"}`.
  - A type is `{"kind", "optional"}`, the fields of `NqlType`. A kind has one
    key, which says what it is: `primitive` (its name), `struct` (a list of
    `{"name", "type"}`) or `list` (`{"alignment", "item"}`).
  - An alignment is an index into the catalog's `alignments`, so two lists
    share an alignment exactly when they have the same index. The list holds
    each alignment's `CatalogEntry` path, which several may share. Indexes are
    given as a walk of the entries meets them: a list before its item, struct
    fields in order.
  - A value is plain JSON, read by its type. An int fits 64 bits, so a reader
    needs 64-bit ints.
- `corpus`, in the order of `tests.queries.CORPUS`: a family has `name`,
  `catalog` and `queries`; an equivalence list has `name`, `kind` (the text of
  its `EquivalenceKind`), `catalog` and `pairs`.

The text is UTF-8 JSON with a final newline. A list or object is on one line
when that line fits in 100 columns, and otherwise has one item per line,
indented by 2. The lists of queries, pairs, catalog entries and corpus entries
always have one item per line.

Run from `python/`:

    uv run python tools/export_corpus.py
"""

from __future__ import annotations

import json
import runpy
from pathlib import Path

from nql.catalog import SchemaCatalog
from nql.types.cardinality import Alignment, CatalogEntry, Minted
from nql.types.element import ListType, PrimitiveType, StructType
from nql.types.type import NqlType
from nql.values import ErrorValue, JsonValue, TypeValue, Value
from tests.catalogs import CATALOGS
from tests.queries import CORPUS, Equivalences, Queries
from tests.type_checked_executor import conforms

REPO = Path(__file__).resolve().parents[2]
CORPUS_PATH = REPO / "rust" / "corpus" / "corpus.json"

WIDTH = 100


class Lines(list[JsonValue]):
    """A list written with one item per line, however short."""


# --- Catalogs -----------------------------------------------------------------


def sample_catalog() -> SchemaCatalog:
    """The playground's sample catalog, `web/python/sample_catalog.py`."""
    module = runpy.run_path(str(REPO / "web" / "python" / "sample_catalog.py"))
    catalog: SchemaCatalog = module["make_catalog"]()
    return catalog


def alignment_path(alignment: Alignment) -> str:
    """The path of the catalog entry `alignment` belongs to."""
    match alignment.origin:
        case CatalogEntry(path=path):
            return path
        case Minted():
            raise AssertionError(f"a catalog type has a minted alignment: {alignment.origin}")


def type_json(nql_type: NqlType, indexes: dict[Alignment, int]) -> JsonValue:
    """`nql_type`, adding the alignments not yet in `indexes` to it."""
    kind: JsonValue
    match nql_type.kind:
        case PrimitiveType(name=name):
            kind = {"primitive": name}
        case StructType(fields=fields):
            kind = {
                "struct": [
                    {"name": f.name, "type": type_json(f.field_type, indexes)} for f in fields
                ]
            }
        case ListType(alignment=alignment, item=item):
            index = indexes.setdefault(alignment, len(indexes))
            kind = {"list": {"alignment": index, "item": type_json(item, indexes)}}
    return {"kind": kind, "optional": nql_type.optional}


def value_json(value: Value) -> JsonValue:
    """`value`, which holds no type or error, and no int beyond 64 bits."""
    match value:
        case TypeValue() | ErrorValue():
            raise AssertionError(f"the export cannot hold {value!r}")
        case dict():
            return {name: value_json(item) for name, item in value.items()}
        case list():
            return [value_json(item) for item in value]
        case int():
            assert value >= -(2**63), f"{value} is below 64 bits"
            assert value < 2**63, f"{value} is above 64 bits"
            return value
        case float() | str() | None:
            return value


def catalog_json(catalog: SchemaCatalog) -> JsonValue:
    """The alignments and entries of `catalog`."""
    indexes: dict[Alignment, int] = {}
    entries = Lines()
    for name in catalog.names():
        nql_type = catalog.get_type(name)
        value = catalog.get_value(name)
        problem = conforms(value, nql_type)
        assert problem is None, f"{name}: {problem}"
        entries.append(
            {"name": name, "type": type_json(nql_type, indexes), "value": value_json(value)}
        )
    paths: list[JsonValue] = [alignment_path(alignment) for alignment in indexes]
    return {"alignments": paths, "entries": entries}


# --- The corpus ---------------------------------------------------------------


def corpus_entry_json(entry: Queries | Equivalences) -> JsonValue:
    """A family or an equivalence list."""
    match entry:
        case Queries(name=name, catalog=catalog, queries=queries):
            return {"name": name, "catalog": catalog.name, "queries": Lines(queries)}
        case Equivalences(name=name, kind=kind, catalog=catalog, pairs=pairs):
            return {
                "name": name,
                "kind": kind.value,
                "catalog": catalog.name,
                "pairs": Lines([first, second] for first, second in pairs),
            }


def export_json() -> JsonValue:
    """Everything the file holds."""
    assert "sample" not in CATALOGS, "the name 'sample' is the playground's catalog"
    catalogs: dict[str, JsonValue] = {
        name: catalog_json(catalog.build()) for name, catalog in CATALOGS.items()
    }
    catalogs["sample"] = catalog_json(sample_catalog())
    return {"catalogs": catalogs, "corpus": Lines(corpus_entry_json(entry) for entry in CORPUS)}


# --- Text ---------------------------------------------------------------------


def one_line(value: JsonValue) -> str:
    """`value` as JSON on one line."""
    return json.dumps(value, ensure_ascii=False, allow_nan=False)


def holds_lines(value: JsonValue) -> bool:
    """Whether `value` is or holds a `Lines` with an item."""
    match value:
        case Lines():
            return len(value) > 0
        case list():
            return any(holds_lines(item) for item in value)
        case dict():
            return any(holds_lines(item) for item in value.values())
        case _:
            return False


def layout(value: JsonValue, indent: int, key: str, comma: str) -> str:
    """`value` as JSON after `key` and before `comma`, starting `indent`
    spaces in."""
    head = " " * indent + key
    line = head + one_line(value) + comma
    fits = len(line) <= WIDTH and not holds_lines(value)
    items: list[tuple[str, JsonValue]]
    match value:
        case dict() if not fits:
            opening, closing = "{", "}"
            items = [(f"{one_line(name)}: ", item) for name, item in value.items()]
        case list() if not fits:
            opening, closing = "[", "]"
            items = [("", item) for item in value]
        case _:
            return line
    lines = [head + opening]
    for position, (item_key, item) in enumerate(items, start=1):
        separator = "," if position < len(items) else ""
        lines.append(layout(item, indent + 2, item_key, separator))
    lines.append(" " * indent + closing + comma)
    return "\n".join(lines)


def export_text() -> str:
    """The text of `rust/corpus/corpus.json`."""
    return layout(export_json(), 0, "", "") + "\n"


def main() -> None:
    CORPUS_PATH.parent.mkdir(parents=True, exist_ok=True)
    CORPUS_PATH.write_text(export_text(), encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
