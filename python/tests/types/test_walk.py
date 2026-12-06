import pytest

from nql.types import walk
from nql.types.cardinality import Axis
from nql.types.default_catalog import INT
from nql.types.element import FieldDef, PrimitiveType, StructType
from nql.types.type import NqlType
from tests.catalogs import table_alignment


def _ints(*axes: Axis) -> NqlType:
    return NqlType(INT, axes, optional=False)


def _record(*axes: Axis, **fields: NqlType) -> NqlType:
    struct = StructType(fields=tuple(FieldDef(name, t) for name, t in fields.items()))
    return NqlType(struct, axes, optional=False)


def _sample_record() -> NqlType:
    """`{xs: int @ (B,), info: {n: int}?} @ (A,)`."""
    info = NqlType(StructType(fields=(FieldDef("n", _ints()),)), optional=True)
    return _record(Axis(table_alignment(), optional=False), xs=_ints(_axis()), info=info)


def _axis() -> Axis:
    return Axis(table_alignment(), optional=False)


def _nothing(_place: walk.Place, _element: walk.Element[None]) -> None:
    return None


def test_a_walk_enters_each_place_before_its_fields_and_leaves_after() -> None:
    events: list[str] = []

    def leave(place: walk.Place, element: walk.Element[None]) -> None:
        events.append(f"leave {place.name}")

    walk.types(
        (_sample_record(),),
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

    assert walk.types((_sample_record(),), leave) == "{xs: int, info: {n: int}}"
    assert walk.types((_record(),), leave) == "{}"


def test_a_walk_walks_several_types_together() -> None:
    a = _record(_axis(), xs=_ints(_axis()), info=_record(n=_ints()))
    b = _record(xs=_ints(), info=_record(_axis(), n=_ints(_axis(), _axis())))
    axes: dict[str, tuple[int, ...]] = {}

    def leave(place: walk.Place, element: walk.Element[None]) -> None:
        axes[place.name] = tuple(len(t.cardinality) for t in place.types)

    walk.types((a, b), leave, name="r")
    assert axes == {"r": (1, 0), "xs": (1, 0), "info": (0, 1), "n": (0, 2)}


@pytest.mark.parametrize(
    "other",
    [
        _record(y=_ints()),
        _record(x=_ints(), y=_ints()),
        _record(),
        _ints(),
    ],
    ids=["field renamed", "field added", "fields dropped", "struct against primitive"],
)
def test_a_walk_rejects_types_of_different_shapes(other: NqlType) -> None:
    with pytest.raises(walk.ShapesDiffer):
        walk.types((_record(x=_ints()), other), _nothing)


def test_a_walk_rejects_fields_in_another_order() -> None:
    with pytest.raises(walk.ShapesDiffer):
        walk.types((_record(x=_ints(), y=_ints()), _record(y=_ints(), x=_ints())), _nothing)


def test_rebuilt_element_is_the_primitive_or_a_struct_of_the_fields() -> None:
    assert walk.rebuilt_element(INT) == INT
    xs = _ints(_axis())
    struct = StructType(fields=(FieldDef("xs", xs),))
    assert walk.rebuilt_element(walk.Fields((("xs", xs),))) == struct
