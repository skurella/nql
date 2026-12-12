from nql.planner.lqp.format import TypeFormatter
from nql.types import walk
from nql.types.cardinality import Axis
from nql.types.default_catalog import INT, TEXT
from nql.types.element import FieldDef, PrimitiveType, StructType
from nql.types.type import NqlType, cardinality_of, element_kind, wrap
from tests.catalogs import table_alignment


def _axis() -> Axis:
    return Axis(table_alignment(), optional=False)


def _ints(*axes: Axis) -> NqlType:
    return wrap(NqlType(INT, optional=False), axes)


def _record(*axes: Axis, **fields: NqlType) -> NqlType:
    struct = StructType(fields=tuple(FieldDef(name, t) for name, t in fields.items()))
    return wrap(NqlType(struct, optional=False), axes)


def _sample_record() -> NqlType:
    """`{xs: int @ (B,), info: {n: int}?} @ (A,)`."""
    info = NqlType(StructType(fields=(FieldDef("n", _ints()),)), optional=True)
    return _record(_axis(), xs=_ints(_axis()), info=info)


def test_a_walk_enters_each_type_before_its_fields_and_leaves_after() -> None:
    formatter = TypeFormatter()
    events: list[str] = []

    def leave(here: NqlType, fields: dict[str, None]) -> None:
        events.append(f"leave {formatter.format(here)}")

    walk.type(
        _sample_record(),
        leave,
        enter=lambda here: events.append(f"enter {formatter.format(here)}"),
    )
    record = "{xs: int @ (B,), info: {n: int}?} @ (A,)"
    assert events == [
        f"enter {record}",
        "enter int @ (B,)",
        "leave int @ (B,)",
        "enter {n: int}?",
        "enter int",
        "leave int",
        "leave {n: int}?",
        f"leave {record}",
    ]


def test_a_walk_gives_leave_the_fields_results_in_order_and_none_for_a_primitive() -> None:
    def leave(here: NqlType, fields: dict[str, str]) -> str:
        match element_kind(here):
            case PrimitiveType(name=name):
                assert fields == {}
                return name
            case StructType():
                return "{" + ", ".join(f"{name}: {text}" for name, text in fields.items()) + "}"

    assert walk.type(_sample_record(), leave) == "{xs: int, info: {n: int}}"
    assert walk.type(_record(), leave) == "{}"


def test_a_rewrite_does_not_enter_a_replaced_type_and_rebuilds_the_others() -> None:
    record = _sample_record()
    visited: list[str] = []
    formatter = TypeFormatter()
    renamed = NqlType(TEXT, optional=False)

    def replace(here: NqlType) -> NqlType | None:
        visited.append(formatter.format(here))
        match cardinality_of(here):
            case ():
                return None
            case _:
                return renamed

    rewritten = walk.rewrite(record, replace)
    # The record is a list, so it is replaced whole and not entered.
    assert rewritten is renamed
    assert visited == ["{xs: int @ (B,), info: {n: int}?} @ (A,)"]
    # A struct that is not a list is rebuilt from its fields' rewrites.
    struct = NqlType(StructType(fields=(FieldDef("xs", _ints(_axis())),)), optional=True)
    assert walk.rewrite(struct, replace) == NqlType(
        StructType(fields=(FieldDef("xs", renamed),)), optional=True
    )
