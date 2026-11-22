import pytest

from nql.types import (
    FieldDef,
    IntType,
    NqlType,
    StructType,
    TextType,
    contains_optional,
    effective_field_type,
    optional_at,
    optional_from,
    relative_field_type,
    same_element,
    same_type,
)
from nql.types.cardinality import Axis, Cardinality
from tests.catalog import table_alignment


def _struct_at(cardinality: Cardinality, *, optional: bool = False) -> NqlType:
    return NqlType(StructType(fields=()), cardinality, optional=optional)


def test_effective_field_type_of_a_field_at_the_struct_is_the_struct_cardinality() -> None:
    axis = Axis(table_alignment(), optional=False)
    assert same_type(
        effective_field_type(NqlType(IntType(), optional=False), _struct_at((axis,))),
        NqlType(IntType(), (axis,), optional=False),
    )


def test_effective_field_type_in_a_singleton_struct_is_the_field_type() -> None:
    nql_type = NqlType(IntType(), (Axis(table_alignment(), optional=False),), optional=True)
    assert same_type(effective_field_type(nql_type, _struct_at(())), nql_type)


def test_effective_field_type_concatenates_without_absorbing_a_shared_prefix() -> None:
    # A field may repeat its struct's alignment, as `nested` in
    # `courses.{nested: courses}` does: the axes are not merged.
    axis = Axis(table_alignment(), optional=False)
    assert same_type(
        effective_field_type(NqlType(IntType(), (axis,), optional=False), _struct_at((axis,))),
        NqlType(IntType(), (axis, axis), optional=False),
    )


def test_a_field_of_an_optional_struct_is_optional() -> None:
    # `{f: int}?` gives `f: int?`.
    assert same_type(
        effective_field_type(NqlType(IntType(), optional=False), _struct_at((), optional=True)),
        NqlType(IntType(), optional=True),
    )


def test_a_list_field_of_an_optional_struct_is_an_optional_list() -> None:
    # `transcript: {marks: list(int?)}?` gives `transcript.marks: list(int?)?`.
    marks_alignment = table_alignment()
    marks = NqlType(IntType(), (Axis(marks_alignment, optional=False),), optional=True)
    transcript = _struct_at((), optional=True)
    assert same_type(
        effective_field_type(marks, transcript),
        NqlType(IntType(), (Axis(marks_alignment, optional=True),), optional=True),
    )


def test_a_field_of_optional_struct_elements_is_optional_past_the_list() -> None:
    # `rows: list({f: int}?)` gives `rows.f: list(int?)`.
    rows_axis = Axis(table_alignment(), optional=False)
    assert same_type(
        effective_field_type(
            NqlType(IntType(), optional=False), _struct_at((rows_axis,), optional=True)
        ),
        NqlType(IntType(), (rows_axis,), optional=True),
    )


def test_relative_field_type_drops_the_leading_axes() -> None:
    outer_axis = Axis(table_alignment(), optional=False)
    inner_axis = Axis(table_alignment(), optional=True)
    nql_type = NqlType(IntType(), (outer_axis, inner_axis), optional=True)
    assert same_type(
        relative_field_type(nql_type, (outer_axis,)),
        NqlType(IntType(), (inner_axis,), optional=True),
    )
    assert same_type(relative_field_type(nql_type, ()), nql_type)


def _struct(*fields: tuple[str, NqlType]) -> NqlType:
    return NqlType(
        StructType(fields=tuple(FieldDef(name, t) for name, t in fields)), optional=False
    )


@pytest.mark.parametrize(
    "other",
    [
        _struct(("y", NqlType(IntType(), optional=False))),
        _struct(),
        _struct(
            ("x", NqlType(IntType(), optional=False)), ("y", NqlType(IntType(), optional=False))
        ),
        _struct(("x", NqlType(TextType(), optional=False))),
        _struct(
            (
                "x",
                NqlType(IntType(), (Axis(table_alignment(), optional=False),), optional=False),
            )
        ),
        _struct(("x", NqlType(IntType(), optional=True))),
    ],
)
def test_same_type_compares_struct_fields_by_name_and_type(other: NqlType) -> None:
    struct = _struct(("x", NqlType(IntType(), optional=False)))
    assert same_type(struct, _struct(("x", NqlType(IntType(), optional=False))))
    assert not same_type(struct, other)
    assert not same_element(struct.element, other.element)


def test_same_type_compares_cardinalities_and_whether_the_element_may_be_null() -> None:
    axis = Axis(table_alignment(), optional=False)
    assert same_type(
        NqlType(IntType(), (axis,), optional=False), NqlType(IntType(), (axis,), optional=False)
    )
    assert not same_type(
        NqlType(IntType(), (axis,), optional=False),
        NqlType(IntType(), (Axis(table_alignment(), optional=False),), optional=False),
    )
    assert not same_type(NqlType(IntType(), optional=False), NqlType(IntType(), optional=True))


def test_optional_at_reads_the_list_at_that_level_or_the_element() -> None:
    nql_type = NqlType(
        IntType(),
        (Axis(table_alignment(), optional=False), Axis(table_alignment(), optional=True)),
        optional=False,
    )
    assert [optional_at(nql_type, depth) for depth in range(3)] == [False, True, False]


def test_optional_from_looks_at_that_level_and_deeper() -> None:
    nql_type = NqlType(
        IntType(),
        (Axis(table_alignment(), optional=True), Axis(table_alignment(), optional=False)),
        optional=False,
    )
    assert optional_from(nql_type, 0)
    assert not optional_from(nql_type, 1)
    assert optional_from(NqlType(IntType(), (), optional=True), 0)


def test_contains_optional_looks_into_struct_fields() -> None:
    inner = _struct(("x", NqlType(IntType(), (), optional=True)))
    assert contains_optional(_struct(("s", inner)))
    assert not contains_optional(_struct(("x", NqlType(IntType(), (), optional=False))))
