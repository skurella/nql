from nql.types import (
    Alignment,
    IntType,
    NqlType,
    StructType,
    effective_field_type,
    relative_field_type,
)


def _struct_at(cardinality: tuple[Alignment, ...]) -> NqlType:
    return NqlType(StructType(fields=()), cardinality)


def test_effective_field_type_of_a_field_at_the_struct_is_the_struct_cardinality() -> None:
    alignment = Alignment()
    assert effective_field_type(NqlType(IntType()), _struct_at((alignment,))) == NqlType(
        IntType(), cardinality=(alignment,)
    )


def test_effective_field_type_in_a_singleton_struct_is_the_field_type() -> None:
    nql_type = NqlType(IntType(), cardinality=(Alignment(),))
    assert effective_field_type(nql_type, _struct_at(())) is nql_type


def test_effective_field_type_concatenates_without_absorbing_a_shared_prefix() -> None:
    # A field may repeat its struct's alignment, as `nested` in
    # `courses.{nested: courses}` does: the axes are not merged.
    alignment = Alignment()
    assert effective_field_type(
        NqlType(IntType(), cardinality=(alignment,)), _struct_at((alignment,))
    ) == NqlType(IntType(), cardinality=(alignment, alignment))


def test_relative_field_type_drops_the_leading_axes() -> None:
    outer_alignment = Alignment()
    inner_alignment = Alignment()
    nql_type = NqlType(IntType(), cardinality=(outer_alignment, inner_alignment))
    assert relative_field_type(nql_type, (outer_alignment,)) == NqlType(
        IntType(), cardinality=(inner_alignment,)
    )
    assert relative_field_type(nql_type, ()) is nql_type


def test_a_field_of_an_optional_struct_is_optional() -> None:
    alignment = Alignment()
    rows = NqlType(StructType(fields=()), (alignment,), (False, True))
    assert effective_field_type(NqlType(IntType()), rows) == NqlType(
        IntType(), (alignment,), (False, True)
    )
