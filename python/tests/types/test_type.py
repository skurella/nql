import pytest

from nql.types.alignments import alignments_of
from nql.types.cardinality import Axis, Cardinality, Minted, has_alignment
from nql.types.default_catalog import INT, TEXT
from nql.types.element import FieldDef, PrimitiveType, StructType
from nql.types.type import (
    NqlType,
    Place,
    ShapesDiffer,
    WalkedElement,
    common_type,
    effective_field_type,
    is_optional_at,
    is_optional_from,
    rebuilt_element,
    relative_field_type,
    same_element,
    same_type,
    walk_types,
)
from tests.catalogs import table_alignment


def _struct_at(cardinality: Cardinality, *, optional: bool = False) -> NqlType:
    return NqlType(StructType(fields=()), cardinality, optional=optional)


def test_effective_field_type_of_a_field_at_the_struct_is_the_struct_cardinality() -> None:
    axis = Axis(table_alignment(), optional=False)
    assert same_type(
        effective_field_type(NqlType(INT, optional=False), _struct_at((axis,))),
        NqlType(INT, (axis,), optional=False),
    )


def test_effective_field_type_in_a_singleton_struct_is_the_field_type() -> None:
    nql_type = NqlType(INT, (Axis(table_alignment(), optional=False),), optional=True)
    assert same_type(effective_field_type(nql_type, _struct_at(())), nql_type)


def test_effective_field_type_concatenates_without_absorbing_a_shared_prefix() -> None:
    # A field may repeat its struct's alignment, as `nested` in
    # `courses.{nested: courses}` does: the axes are not merged.
    axis = Axis(table_alignment(), optional=False)
    assert same_type(
        effective_field_type(NqlType(INT, (axis,), optional=False), _struct_at((axis,))),
        NqlType(INT, (axis, axis), optional=False),
    )


def test_a_field_of_an_optional_struct_is_optional() -> None:
    # `{f: int}?` gives `f: int?`.
    assert same_type(
        effective_field_type(NqlType(INT, optional=False), _struct_at((), optional=True)),
        NqlType(INT, optional=True),
    )


def test_a_list_field_of_an_optional_struct_is_an_optional_list() -> None:
    # `transcript: {marks: list(int?)}?` gives `transcript.marks: list(int?)?`.
    marks_alignment = table_alignment()
    marks = NqlType(INT, (Axis(marks_alignment, optional=False),), optional=True)
    transcript = _struct_at((), optional=True)
    assert same_type(
        effective_field_type(marks, transcript),
        NqlType(INT, (Axis(marks_alignment, optional=True),), optional=True),
    )


def test_a_field_of_optional_struct_elements_is_optional_past_the_list() -> None:
    # `rows: list({f: int}?)` gives `rows.f: list(int?)`.
    rows_axis = Axis(table_alignment(), optional=False)
    assert same_type(
        effective_field_type(NqlType(INT, optional=False), _struct_at((rows_axis,), optional=True)),
        NqlType(INT, (rows_axis,), optional=True),
    )


def test_relative_field_type_drops_the_leading_axes() -> None:
    outer_axis = Axis(table_alignment(), optional=False)
    inner_axis = Axis(table_alignment(), optional=True)
    nql_type = NqlType(INT, (outer_axis, inner_axis), optional=True)
    assert same_type(
        relative_field_type(nql_type, (outer_axis,)),
        NqlType(INT, (inner_axis,), optional=True),
    )
    assert same_type(relative_field_type(nql_type, ()), nql_type)


def _struct(*fields: tuple[str, NqlType]) -> NqlType:
    return NqlType(
        StructType(fields=tuple(FieldDef(name, t) for name, t in fields)), optional=False
    )


@pytest.mark.parametrize(
    "other",
    [
        _struct(("y", NqlType(INT, optional=False))),
        _struct(),
        _struct(("x", NqlType(INT, optional=False)), ("y", NqlType(INT, optional=False))),
        _struct(("x", NqlType(TEXT, optional=False))),
        _struct(
            (
                "x",
                NqlType(INT, (Axis(table_alignment(), optional=False),), optional=False),
            )
        ),
        _struct(("x", NqlType(INT, optional=True))),
    ],
)
def test_same_type_compares_struct_fields_by_name_and_type(other: NqlType) -> None:
    struct = _struct(("x", NqlType(INT, optional=False)))
    assert same_type(struct, _struct(("x", NqlType(INT, optional=False))))
    assert not same_type(struct, other)
    assert not same_element(struct.element, other.element)


def test_same_type_compares_cardinalities_and_whether_the_element_may_be_null() -> None:
    axis = Axis(table_alignment(), optional=False)
    assert same_type(NqlType(INT, (axis,), optional=False), NqlType(INT, (axis,), optional=False))
    assert not same_type(
        NqlType(INT, (axis,), optional=False),
        NqlType(INT, (Axis(table_alignment(), optional=False),), optional=False),
    )
    assert not same_type(NqlType(INT, optional=False), NqlType(INT, optional=True))


def test_optional_at_reads_the_list_at_that_level_or_the_element() -> None:
    nql_type = NqlType(
        INT,
        (Axis(table_alignment(), optional=False), Axis(table_alignment(), optional=True)),
        optional=False,
    )
    assert [is_optional_at(nql_type, depth) for depth in range(3)] == [False, True, False]


def test_optional_from_looks_at_that_level_and_deeper() -> None:
    nql_type = NqlType(
        INT,
        (Axis(table_alignment(), optional=True), Axis(table_alignment(), optional=False)),
        optional=False,
    )
    assert is_optional_from(nql_type, 0)
    assert not is_optional_from(nql_type, 1)
    assert is_optional_from(NqlType(INT, (), optional=True), 0)


def _ints_in(name: str, *, list_optional: bool, element_optional: bool) -> NqlType:
    """A struct whose one field `name` is a list of ints with a catalog alignment."""
    field_type = NqlType(
        INT, (Axis(table_alignment(), optional=list_optional),), optional=element_optional
    )
    return NqlType(StructType(fields=(FieldDef(name, field_type),)), optional=False)


def test_same_type_without_alignments_or_optional_compares_the_shape() -> None:
    # Each `_ints_in` mints its own alignment, also inside the struct field.
    a = _ints_in("xs", list_optional=False, element_optional=False)
    b = _ints_in("xs", list_optional=True, element_optional=True)
    assert same_type(a, b, alignments=False, optional=False)
    assert not same_type(a, b, alignments=False)
    same_flags = _ints_in("xs", list_optional=False, element_optional=False)
    assert not same_type(a, same_flags)
    assert same_type(a, same_flags, alignments=False)


def test_same_type_without_alignments_or_optional_compares_names_and_levels() -> None:
    assert not same_type(
        _ints_in("xs", list_optional=False, element_optional=False),
        _ints_in("ys", list_optional=False, element_optional=False),
        alignments=False,
        optional=False,
    )
    assert not same_type(
        NqlType(INT, optional=False),
        NqlType(TEXT, optional=False),
        alignments=False,
        optional=False,
    )
    assert not same_type(
        NqlType(INT, optional=False),
        NqlType(INT, (Axis(table_alignment(), optional=False),), optional=False),
        alignments=False,
        optional=False,
    )


def test_common_type_is_optional_where_one_is_with_fresh_alignments() -> None:
    a = _ints_in("xs", list_optional=False, element_optional=True)
    b = _ints_in("xs", list_optional=True, element_optional=False)
    common = common_type([a, b], Minted.LITERAL)
    assert common is not None
    assert same_type(
        common, _ints_in("xs", list_optional=True, element_optional=True), alignments=False
    )
    for alignment in alignments_of(common):
        assert alignment.origin is Minted.LITERAL
        assert not has_alignment((*_axes_of(a), *_axes_of(b)), alignment)


def test_common_type_of_one_type_mints_fresh_alignments() -> None:
    a = _ints_in("xs", list_optional=False, element_optional=False)
    common = common_type([a], Minted.LITERAL)
    assert common is not None
    assert same_type(common, a, alignments=False)
    assert not same_type(common, a)


def test_common_type_is_none_for_different_shapes() -> None:
    a = _ints_in("xs", list_optional=False, element_optional=False)
    b = _ints_in("ys", list_optional=False, element_optional=False)
    assert common_type([a, b], Minted.LITERAL) is None


def _axes_of(nql_type: NqlType) -> tuple[Axis, ...]:
    struct = nql_type.element
    assert isinstance(struct, StructType)
    return struct.fields[0].field_type.cardinality


# --- Walking types ------------------------------------------------------------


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


def _nothing(_place: Place, _element: WalkedElement[None]) -> None:
    return None


def test_walk_types_enters_each_place_before_its_fields_and_leaves_after() -> None:
    events: list[str] = []

    def leave(place: Place, element: WalkedElement[None]) -> None:
        events.append(f"leave {place.name}")

    walk_types(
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


def test_walk_types_gives_leave_the_primitive_or_the_fields_results_in_order() -> None:
    def leave(place: Place, element: WalkedElement[str]) -> str:
        match element:
            case PrimitiveType(name=name):
                return name
            case tuple() as fields:
                return "{" + ", ".join(f"{name}: {text}" for name, text in fields) + "}"

    assert walk_types((_sample_record(),), leave) == "{xs: int, info: {n: int}}"
    assert walk_types((_record(),), leave) == "{}"


def test_walk_types_walks_several_types_together() -> None:
    a = _record(_axis(), xs=_ints(_axis()), info=_record(n=_ints()))
    b = _record(xs=_ints(), info=_record(_axis(), n=_ints(_axis(), _axis())))
    axes: dict[str, tuple[int, ...]] = {}

    def leave(place: Place, element: WalkedElement[None]) -> None:
        axes[place.name] = tuple(len(t.cardinality) for t in place.types)

    walk_types((a, b), leave, name="r")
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
def test_walk_types_rejects_types_of_different_shapes(other: NqlType) -> None:
    with pytest.raises(ShapesDiffer):
        walk_types((_record(x=_ints()), other), _nothing)


def test_walk_types_rejects_fields_in_another_order() -> None:
    with pytest.raises(ShapesDiffer):
        walk_types((_record(x=_ints(), y=_ints()), _record(y=_ints(), x=_ints())), _nothing)


def test_rebuilt_element_is_the_primitive_or_a_struct_of_the_fields() -> None:
    assert rebuilt_element(INT) == INT
    xs = _ints(_axis())
    assert rebuilt_element((("xs", xs),)) == StructType(fields=(FieldDef("xs", xs),))
