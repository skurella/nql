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


def test_a_walk_enters_each_place_before_its_fields_and_leaves_after() -> None:
    events: list[str] = []

    def leave(place: walk.Place, element: walk.Element[None]) -> None:
        events.append(f"leave {place.name}")

    walk.type(
        _sample_record(),
        leave,
        enter=lambda place: events.append(f"enter {place.name}"),
        name="r",
    )
    assert events == [
        "enter r",
        "enter xs",
        "leave xs",
        "enter info",
        "enter n",
        "leave n",
        "leave info",
        "leave r",
    ]


def test_a_walk_gives_leave_the_primitive_or_the_fields_results_in_order() -> None:
    def leave(place: walk.Place, element: walk.Element[str]) -> str:
        match element:
            case PrimitiveType(name=name):
                return name
            case walk.Fields() as fields:
                return "{" + ", ".join(f"{name}: {text}" for name, text in fields) + "}"

    assert walk.type(_sample_record(), leave) == "{xs: int, info: {n: int}}"
    assert walk.type(_record(), leave) == "{}"


def test_a_walk_gives_each_place_its_field_type() -> None:
    record = _sample_record()
    types: dict[str, NqlType] = {}

    def leave(place: walk.Place, element: walk.Element[None]) -> None:
        types[place.name] = place.type

    walk.type(record, leave, name="r")
    struct = record.element
    assert isinstance(struct, StructType)
    info = struct.get_field("info").field_type
    assert types == {
        "r": record,
        "xs": struct.get_field("xs").field_type,
        "info": info,
        "n": NqlType(INT, optional=False),
    }
    assert types["info"] is info


def test_rebuilt_element_is_the_primitive_or_a_struct_of_the_fields() -> None:
    assert walk.rebuilt_element(INT) == INT
    xs = _ints(_axis())
    struct = StructType(fields=(FieldDef("xs", xs),))
    assert walk.rebuilt_element(walk.Fields((("xs", xs),))) == struct
