import pytest

from nql.types.alignments import alignments_of
from nql.types.cardinality import Axis, Cardinality, Minted, has_alignment
from nql.types.default_catalog import INT, TEXT
from nql.types.element import FieldDef, StructType
from nql.types.type import (
    NqlType,
    cardinality_of,
    common_type,
    effective_field_type,
    element_kind,
    element_of,
    is_optional_at,
    optional_at,
    outermost_optional_depth,
    relative_field_type,
    same_kind,
    same_type,
    strip,
    wrap,
)
from tests.catalogs import table_alignment


def _struct_at(cardinality: Cardinality, *, optional: bool = False) -> NqlType:
    return wrap(NqlType(StructType(fields=()), optional=optional), cardinality)


def test_effective_field_type_of_a_field_at_the_struct_is_the_struct_cardinality() -> None:
    axis = Axis(table_alignment(), optional=False)
    assert same_type(
        effective_field_type(NqlType(INT, optional=False), _struct_at((axis,))),
        wrap(NqlType(INT, optional=False), (axis,)),
    )


def test_effective_field_type_in_a_singleton_struct_is_the_field_type() -> None:
    nql_type = wrap(NqlType(INT, optional=True), (Axis(table_alignment(), optional=False),))
    assert same_type(effective_field_type(nql_type, _struct_at(())), nql_type)


def test_effective_field_type_concatenates_without_absorbing_a_shared_prefix() -> None:
    # A field may repeat its struct's alignment, as `nested` in
    # `courses->{nested: courses}` does: the axes are not merged.
    axis = Axis(table_alignment(), optional=False)
    assert same_type(
        effective_field_type(wrap(NqlType(INT, optional=False), (axis,)), _struct_at((axis,))),
        wrap(NqlType(INT, optional=False), (axis, axis)),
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
    marks = wrap(NqlType(INT, optional=True), (Axis(marks_alignment, optional=False),))
    transcript = _struct_at((), optional=True)
    assert same_type(
        effective_field_type(marks, transcript),
        wrap(NqlType(INT, optional=True), (Axis(marks_alignment, optional=True),)),
    )


def test_a_field_of_optional_struct_elements_is_optional_past_the_list() -> None:
    # `rows: list({f: int}?)` gives `rows->f: list(int?)`.
    rows_axis = Axis(table_alignment(), optional=False)
    assert same_type(
        effective_field_type(NqlType(INT, optional=False), _struct_at((rows_axis,), optional=True)),
        wrap(NqlType(INT, optional=True), (rows_axis,)),
    )


def test_relative_field_type_drops_the_leading_axes() -> None:
    outer_axis = Axis(table_alignment(), optional=False)
    inner_axis = Axis(table_alignment(), optional=True)
    nql_type = wrap(NqlType(INT, optional=True), (outer_axis, inner_axis))
    assert same_type(
        relative_field_type(nql_type, (outer_axis,)),
        wrap(NqlType(INT, optional=True), (inner_axis,)),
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
                wrap(NqlType(INT, optional=False), (Axis(table_alignment(), optional=False),)),
            )
        ),
        _struct(("x", NqlType(INT, optional=True))),
    ],
)
def test_same_type_compares_struct_fields_by_name_and_type(other: NqlType) -> None:
    struct = _struct(("x", NqlType(INT, optional=False)))
    assert same_type(struct, _struct(("x", NqlType(INT, optional=False))))
    assert not same_type(struct, other)
    assert not same_kind(element_kind(struct), element_kind(other))


def test_same_type_compares_cardinalities_and_whether_the_element_may_be_null() -> None:
    axis = Axis(table_alignment(), optional=False)
    assert same_type(
        wrap(NqlType(INT, optional=False), (axis,)), wrap(NqlType(INT, optional=False), (axis,))
    )
    assert not same_type(
        wrap(NqlType(INT, optional=False), (axis,)),
        wrap(NqlType(INT, optional=False), (Axis(table_alignment(), optional=False),)),
    )
    assert not same_type(NqlType(INT, optional=False), NqlType(INT, optional=True))


def test_optional_at_reads_the_list_at_that_level_or_the_element() -> None:
    nql_type = wrap(
        NqlType(INT, optional=False),
        (Axis(table_alignment(), optional=False), Axis(table_alignment(), optional=True)),
    )
    assert [is_optional_at(nql_type, depth) for depth in range(3)] == [False, True, False]


def test_optional_at_makes_the_value_at_that_level_optional() -> None:
    first, second = (Axis(table_alignment(), optional=False) for _ in range(2))
    nql_type = wrap(NqlType(INT, optional=False), (first, second))
    assert [is_optional_at(optional_at(nql_type, depth), depth) for depth in range(3)] == [True] * 3
    assert cardinality_of(optional_at(nql_type, 1)) == (
        first,
        Axis(second.alignment, optional=True),
    )
    assert not is_optional_at(optional_at(nql_type, 1), 0)


def test_outermost_optional_depth_goes_inward_from_the_depth() -> None:
    # list(list(int?)?): the inner lists and the element may be null.
    nql_type = wrap(
        NqlType(INT, optional=True),
        (Axis(table_alignment(), optional=False), Axis(table_alignment(), optional=True)),
    )
    assert [outermost_optional_depth(nql_type, depth) for depth in range(3)] == [1, 1, 2]
    assert outermost_optional_depth(NqlType(INT, optional=False), 0) is None
    present_lists = wrap(NqlType(INT, optional=False), (Axis(table_alignment(), optional=False),))
    assert outermost_optional_depth(present_lists, 0) is None


def _ints_in(name: str, *, list_optional: bool, element_optional: bool) -> NqlType:
    """A struct whose one field `name` is a list of ints with a catalog alignment."""
    field_type = wrap(
        NqlType(INT, optional=element_optional), (Axis(table_alignment(), optional=list_optional),)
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
        wrap(NqlType(INT, optional=False), (Axis(table_alignment(), optional=False),)),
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
    struct = element_kind(nql_type)
    assert isinstance(struct, StructType)
    return cardinality_of(struct.fields[0].field_type)


# --- The axis view -----------------------------------------------------------


def _int_in_lists(*axes_optional: bool, optional: bool) -> NqlType:
    """An int under one list level per flag, outermost first; each flag says
    whether that level's list may be null."""
    axes = tuple(Axis(table_alignment(), optional=flag) for flag in axes_optional)
    return wrap(NqlType(INT, optional=optional), axes)


@pytest.mark.parametrize(
    "nql_type",
    [
        _int_in_lists(optional=False),
        _int_in_lists(True, optional=False),
        _int_in_lists(False, True, optional=True),
    ],
    ids=["int", "list(int)?", "list(list(int?)?)"],
)
def test_wrap_of_the_cardinality_and_element_is_the_type(nql_type: NqlType) -> None:
    assert same_type(wrap(element_of(nql_type), cardinality_of(nql_type)), nql_type)


def test_element_of_is_the_type_under_every_list_level() -> None:
    # `list(list(int?)?)` holds `int?`.
    assert same_type(
        element_of(_int_in_lists(False, True, optional=True)), NqlType(INT, optional=True)
    )


@pytest.mark.parametrize("depth", [0, 1, 2])
def test_strip_removes_the_first_levels(depth: int) -> None:
    nql_type = _int_in_lists(False, True, optional=True)
    stripped = strip(nql_type, depth)
    assert same_type(wrap(stripped, cardinality_of(nql_type)[:depth]), nql_type)
    assert len(cardinality_of(stripped)) == 2 - depth


def test_wrap_puts_the_cardinality_outside_the_type_s_own_levels() -> None:
    outer = Axis(table_alignment(), optional=True)
    inner = Axis(table_alignment(), optional=False)
    assert same_type(
        wrap(wrap(NqlType(TEXT, optional=False), (inner,)), (outer,)),
        wrap(NqlType(TEXT, optional=False), (outer, inner)),
    )
