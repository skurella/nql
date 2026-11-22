"""How the builder carries optional flags it is given (docs/types.md). No
catalog of the site declares optional types yet; null propagation through
operators comes later."""

import pytest

from nql.catalog import SchemaCatalog
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter
from nql.planner.parser import Parser
from nql.types import FieldDef, IntType, NqlType, StructType
from nql.types.cardinality import Alignment, Axis


def _catalog() -> SchemaCatalog:
    catalog = SchemaCatalog()
    int_ = NqlType(IntType(), optional=False)
    optional_int = NqlType(IntType(), optional=True)

    def struct(**fields: NqlType) -> StructType:
        return StructType(fields=tuple(FieldDef(name, t) for name, t in fields.items()))

    catalog.register("mark", optional_int, 0)
    catalog.register(
        "xs", NqlType(IntType(), (Axis(Alignment(), optional=False),), optional=False), []
    )
    catalog.register(
        "marks", NqlType(IntType(), (Axis(Alignment(), optional=False),), optional=True), []
    )
    catalog.register(
        "ys", NqlType(IntType(), (Axis(Alignment(), optional=True),), optional=False), []
    )
    catalog.register("r", NqlType(struct(f=int_, g=optional_int), optional=True), {"f": 0, "g": 0})
    catalog.register(
        "rows", NqlType(struct(f=int_), (Axis(Alignment(), optional=False),), optional=True), []
    )
    catalog.register(
        "nest",
        NqlType(
            IntType(),
            (Axis(Alignment(), optional=False), Axis(Alignment(), optional=True)),
            optional=True,
        ),
        [],
    )
    return catalog


@pytest.mark.parametrize(
    ("source", "expected"),
    [
        # A field of an optional struct is optional; `T??` is `T?`.
        ("r.f", "int?"),
        ("r.g", "int?"),
        ("rows.f", "int? @ (A,)"),
        # A filter keeps the elements as they are, and whether the list may be null.
        ("marks[true]", "int? @ (A,)"),
        ("ys[true]", "int @ (A?,)"),
        ("rows[true]", "{f: int}? @ (A,)"),
        # flatten keeps the elements as they are.
        ("flatten(nest)", "int? @ (A,)"),
        # A lift repeats values, nulls included.
        ("xs.(mark)", "int? @ (A,)"),
        ("xs.(ys)", "int @ (A, B?)"),
        ("rows.{a: mark}", "{a: int?} @ (A,)"),
        ("{a: mark}", "{a: int?}"),
    ],
)
def test_built_types_carry_optional_flags(source: str, expected: str) -> None:
    plan = Builder(_catalog()).build(Parser().parse(source))
    assert TypeFormatter().format(plan.output_type) == expected
