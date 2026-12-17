"""What an aggregate, `group` or `flatten` of an optional list gives where
the list is null."""

import pytest

from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.types.cardinality import Axis
from nql.types.default_catalog import INT
from nql.types.element import FieldDef, StructType
from nql.types.type import NqlType, wrap
from nql.values import Value
from tests.catalogs import build_optional_catalog, table_alignment


def _run(source: str, catalog: SchemaCatalog) -> Value:
    return Executor(catalog).execute(Builder(catalog).build(Parser().parse(source)))


def _null_lists_catalog() -> SchemaCatalog:
    """`ns`, a null optional list of structs `{v: int}`, and `nns`, a null
    optional list of lists of ints."""
    catalog = SchemaCatalog()
    v = StructType(fields=(FieldDef("v", NqlType(INT, optional=False)),))
    catalog.register(
        "ns", wrap(NqlType(v, optional=False), (Axis(table_alignment(), optional=True),)), None
    )
    catalog.register(
        "nns",
        wrap(
            NqlType(INT, optional=False),
            (Axis(table_alignment(), optional=True), Axis(table_alignment(), optional=False)),
        ),
        None,
    )
    return catalog


# Each query with its result on the optional catalog. `people` is Ada
# (scores [3, 4]), Bo (scores null) and Cy (scores []).
ON_THE_OPTIONAL_CATALOG: list[tuple[str, Value]] = [
    ("people.(count(scores))", [2, None, 0]),
    ("people.(sum(scores))", [7, None, 0]),
    ("people.(max(scores))", [4, None, None]),
    ("count(ys)", None),
    ("count(zs)", 2),
]

# Each query with its result on a catalog of null optional lists.
ON_NULL_LISTS: list[tuple[str, Value]] = [
    ("count(ns)", None),
    ("group(ns)", None),
    ("group(ns, by: {v}, into: {n: count(it)})", None),
    ("count(group(ns))", None),
    ("flatten(nns)", None),
    ("count(flatten(nns))", None),
]


@pytest.mark.parametrize(("source", "expected"), ON_THE_OPTIONAL_CATALOG)
def test_a_null_list_gives_null(source: str, expected: Value) -> None:
    assert _run(source, build_optional_catalog()) == expected


@pytest.mark.parametrize(("source", "expected"), ON_NULL_LISTS)
def test_group_and_flatten_of_a_null_list_give_null(source: str, expected: Value) -> None:
    assert _run(source, _null_lists_catalog()) == expected
