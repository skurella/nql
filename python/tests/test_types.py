import pytest

from nql.types import (
    FieldDef,
    IntType,
    NqlType,
    StructType,
    TextType,
    effective_field_type,
    relative_field_type,
    same_element,
    same_type,
)
from nql.types.cardinality import Alignment, Axis, Cardinality, same_cardinality


def _struct_at(cardinality: Cardinality, *, optional: bool = False) -> NqlType:
    return NqlType(StructType(fields=()), cardinality, optional)


def test_effective_field_type_of_a_field_at_the_struct_is_the_struct_cardinality() -> None:
    axis = Axis(Alignment())
    assert same_type(
        effective_field_type(NqlType(IntType()), _struct_at((axis,))),
        NqlType(IntType(), (axis,)),
    )


def test_effective_field_type_in_a_singleton_struct_is_the_field_type() -> None:
    nql_type = NqlType(IntType(), (Axis(Alignment()),), optional=True)
    assert effective_field_type(nql_type, _struct_at(())) is nql_type


def test_effective_field_type_concatenates_without_absorbing_a_shared_prefix() -> None:
    # A field may repeat its struct's alignment, as `nested` in
    # `courses.{nested: courses}` does: the axes are not merged.
    axis = Axis(Alignment())
    assert same_type(
        effective_field_type(NqlType(IntType(), (axis,)), _struct_at((axis,))),
        NqlType(IntType(), (axis, axis)),
    )


def test_a_field_of_an_optional_struct_is_optional() -> None:
    # `{f: int}?` gives `f: int?`.
    assert same_type(
        effective_field_type(NqlType(IntType()), _struct_at((), optional=True)),
        NqlType(IntType(), optional=True),
    )


def test_a_list_field_of_an_optional_struct_is_an_optional_list() -> None:
    # `transcript: {marks: list(int?)}?` gives `transcript.marks: list(int?)?`.
    marks_alignment = Alignment()
    marks = NqlType(IntType(), (Axis(marks_alignment),), optional=True)
    transcript = _struct_at((), optional=True)
    assert same_type(
        effective_field_type(marks, transcript),
        NqlType(IntType(), (Axis(marks_alignment, optional=True),), optional=True),
    )


def test_a_field_of_optional_struct_elements_is_optional_past_the_list() -> None:
    # `rows: list({f: int}?)` gives `rows.f: list(int?)`.
    rows_axis = Axis(Alignment())
    assert same_type(
        effective_field_type(NqlType(IntType()), _struct_at((rows_axis,), optional=True)),
        NqlType(IntType(), (rows_axis,), optional=True),
    )


def test_relative_field_type_drops_the_leading_axes() -> None:
    outer_axis = Axis(Alignment())
    inner_axis = Axis(Alignment(), optional=True)
    nql_type = NqlType(IntType(), (outer_axis, inner_axis), optional=True)
    assert same_type(
        relative_field_type(nql_type, (outer_axis,)),
        NqlType(IntType(), (inner_axis,), optional=True),
    )
    assert relative_field_type(nql_type, ()) is nql_type


def test_same_cardinality_compares_axes_by_position() -> None:
    a, b = Axis(Alignment()), Axis(Alignment())
    assert same_cardinality((a, b), (a, b))
    assert same_cardinality((), ())
    assert not same_cardinality((a, b), (b, a))
    assert not same_cardinality((a,), (a, a))
    assert not same_cardinality((a,), (Axis(Alignment()),))


def test_same_cardinality_compares_whether_lists_may_be_null() -> None:
    alignment = Alignment()
    assert not same_cardinality((Axis(alignment),), (Axis(alignment, optional=True),))


def _struct(*fields: tuple[str, NqlType]) -> NqlType:
    return NqlType(StructType(fields=tuple(FieldDef(name, t) for name, t in fields)))


@pytest.mark.parametrize(
    "other",
    [
        _struct(("y", NqlType(IntType()))),
        _struct(),
        _struct(("x", NqlType(IntType())), ("y", NqlType(IntType()))),
        _struct(("x", NqlType(TextType()))),
        _struct(("x", NqlType(IntType(), (Axis(Alignment()),)))),
        _struct(("x", NqlType(IntType(), optional=True))),
    ],
)
def test_same_type_compares_struct_fields_by_name_and_type(other: NqlType) -> None:
    struct = _struct(("x", NqlType(IntType())))
    assert same_type(struct, _struct(("x", NqlType(IntType()))))
    assert not same_type(struct, other)
    assert not same_element(struct.element, other.element)


def test_same_type_compares_cardinalities_and_whether_the_element_may_be_null() -> None:
    axis = Axis(Alignment())
    assert same_type(NqlType(IntType(), (axis,)), NqlType(IntType(), (axis,)))
    assert not same_type(NqlType(IntType(), (axis,)), NqlType(IntType(), (Axis(Alignment()),)))
    assert not same_type(NqlType(IntType()), NqlType(IntType(), optional=True))
