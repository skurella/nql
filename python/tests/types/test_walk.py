from nql.planner.lqp.format import TypeFormatter
from nql.types import walk
from nql.types.cardinality import Axis
from nql.types.default_catalog import INT
from nql.types.element import FieldDef, PrimitiveType, StructType
from nql.types.type import NqlType
from tests.catalogs import table_alignment


def _axis() -> Axis:
    return Axis(table_alignment(), optional=False)


def _ints(*axes: Axis) -> NqlType:
    return NqlType(INT, axes, optional=False)


def _record(*axes: Axis, **fields: NqlType) -> NqlType:
    struct = StructType(fields=tuple(FieldDef(name, t) for name, t in fields.items()))
    return NqlType(struct, axes, optional=False)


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
        match here.element:
            case PrimitiveType(name=name):
                assert fields == {}
                return name
            case StructType():
                return "{" + ", ".join(f"{name}: {text}" for name, text in fields.items()) + "}"

    assert walk.type(_sample_record(), leave) == "{xs: int, info: {n: int}}"
    assert walk.type(_record(), leave) == "{}"


def test_rebuilt_element_is_the_primitive_or_a_struct_of_the_fields() -> None:
    assert walk.rebuilt_element(_ints(), {}) == INT
    xs = _ints(_axis())
    struct = StructType(fields=(FieldDef("xs", xs),))
    assert walk.rebuilt_element(_record(xs=_ints()), {"xs": xs}) == struct
