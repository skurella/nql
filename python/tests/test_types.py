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
from nql.types.cardinality import Alignment, same_cardinality


def test_effective_field_type_of_a_field_at_the_struct_is_the_struct_cardinality() -> None:
    alignment = Alignment()
    assert effective_field_type(NqlType(IntType()), (alignment,)) == NqlType(
        IntType(), cardinality=(alignment,)
    )


def test_effective_field_type_in_a_singleton_struct_is_the_field_type() -> None:
    nql_type = NqlType(IntType(), cardinality=(Alignment(),))
    assert effective_field_type(nql_type, ()) is nql_type


def test_effective_field_type_concatenates_without_absorbing_a_shared_prefix() -> None:
    # A field may repeat its struct's alignment, as `nested` in
    # `courses.{nested: courses}` does: the axes are not merged.
    alignment = Alignment()
    assert effective_field_type(
        NqlType(IntType(), cardinality=(alignment,)), (alignment,)
    ) == NqlType(IntType(), cardinality=(alignment, alignment))


def test_relative_field_type_drops_the_leading_axes() -> None:
    outer_alignment = Alignment()
    inner_alignment = Alignment()
    nql_type = NqlType(IntType(), cardinality=(outer_alignment, inner_alignment))
    assert relative_field_type(nql_type, (outer_alignment,)) == NqlType(
        IntType(), cardinality=(inner_alignment,)
    )
    assert relative_field_type(nql_type, ()) is nql_type


def test_same_cardinality_compares_alignments_by_position() -> None:
    a, b = Alignment(), Alignment()
    assert same_cardinality((a, b), (a, b))
    assert same_cardinality((), ())
    assert not same_cardinality((a, b), (b, a))
    assert not same_cardinality((a,), (a, a))
    assert not same_cardinality((a,), (Alignment(),))


def _struct(*fields: tuple[str, NqlType]) -> NqlType:
    return NqlType(StructType(fields=tuple(FieldDef(name, t) for name, t in fields)))


@pytest.mark.parametrize(
    "other",
    [
        _struct(("y", NqlType(IntType()))),
        _struct(),
        _struct(("x", NqlType(IntType())), ("y", NqlType(IntType()))),
        _struct(("x", NqlType(TextType()))),
        _struct(("x", NqlType(IntType(), cardinality=(Alignment(),)))),
    ],
)
def test_same_type_compares_struct_fields_by_name_and_type(other: NqlType) -> None:
    struct = _struct(("x", NqlType(IntType())))
    assert same_type(struct, _struct(("x", NqlType(IntType()))))
    assert not same_type(struct, other)
    assert not same_element(struct.element, other.element)


def test_same_type_compares_cardinalities() -> None:
    alignment = Alignment()
    assert same_type(NqlType(IntType(), (alignment,)), NqlType(IntType(), (alignment,)))
    assert not same_type(NqlType(IntType(), (alignment,)), NqlType(IntType(), (Alignment(),)))
