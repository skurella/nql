from nql.types import (
    Alignment,
    IntType,
    NqlType,
    common_cardinality,
    effective_type,
    lower_cardinality,
)


def test_effective_type_of_a_field_at_the_struct_is_the_struct_cardinality() -> None:
    alignment = Alignment()
    assert effective_type(NqlType(IntType()), (alignment,)) == NqlType(
        IntType(), cardinality=(alignment,)
    )


def test_effective_type_in_a_singleton_struct_is_the_field_type() -> None:
    nql_type = NqlType(IntType(), cardinality=(Alignment(),))
    assert effective_type(nql_type, ()) is nql_type


def test_effective_type_concatenates_without_absorbing_a_shared_prefix() -> None:
    # A field may repeat its struct's alignment, as `nested` in
    # `courses.{nested: courses}` does: the levels are not merged.
    alignment = Alignment()
    assert effective_type(NqlType(IntType(), cardinality=(alignment,)), (alignment,)) == NqlType(
        IntType(), cardinality=(alignment, alignment)
    )


def test_lower_cardinality_drops_the_leading_levels() -> None:
    outer_alignment = Alignment()
    inner_alignment = Alignment()
    nql_type = NqlType(IntType(), cardinality=(outer_alignment, inner_alignment))
    assert lower_cardinality(nql_type, 1) == NqlType(IntType(), cardinality=(inner_alignment,))
    assert lower_cardinality(nql_type, 0) is nql_type


def test_common_cardinality_is_the_longer_operand() -> None:
    outer_alignment = Alignment()
    inner_alignment = Alignment()
    assert common_cardinality((), ()) == ()
    assert common_cardinality((outer_alignment,), ()) == (outer_alignment,)
    assert common_cardinality((outer_alignment,), (outer_alignment, inner_alignment)) == (
        outer_alignment,
        inner_alignment,
    )
