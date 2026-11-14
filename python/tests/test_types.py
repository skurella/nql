import pytest

from nql.types import (
    Alignment,
    IntType,
    NqlType,
    aggregate_cardinality,
    common_cardinality,
    lift_cardinality,
)


def test_lift_cardinality_singleton_to_parent() -> None:
    alignment = Alignment()
    assert lift_cardinality(NqlType(IntType()), (alignment,)) == NqlType(
        IntType(), cardinality=(alignment,)
    )


def test_lift_cardinality_same_cardinality_is_identity() -> None:
    alignment = Alignment()
    nql_type = NqlType(IntType(), cardinality=(alignment,))
    assert lift_cardinality(nql_type, (alignment,)) is nql_type


def test_lift_cardinality_natural_nesting_is_identity() -> None:
    outer_alignment = Alignment()
    inner_alignment = Alignment()
    nql_type = NqlType(IntType(), cardinality=(outer_alignment, inner_alignment))
    assert lift_cardinality(nql_type, (outer_alignment,)) is nql_type


def test_lift_cardinality_unrelated_under_parent() -> None:
    parent_alignment = Alignment()
    value_alignment = Alignment()
    assert lift_cardinality(
        NqlType(IntType(), cardinality=(value_alignment,)), (parent_alignment,)
    ) == (NqlType(IntType(), cardinality=(parent_alignment, value_alignment)))


def test_lift_cardinality_absorbs_shared_outer_prefix() -> None:
    a = Alignment()
    b = Alignment()
    c = Alignment()
    assert lift_cardinality(
        NqlType(IntType(), cardinality=(a, c)),
        (a, b),
    ) == NqlType(IntType(), cardinality=(a, b, c))


def test_lift_cardinality_rejects_overlapping_suffixes() -> None:
    a = Alignment()
    b = Alignment()
    c = Alignment()
    d = Alignment()
    with pytest.raises(AssertionError, match="not supported"):
        lift_cardinality(
            NqlType(IntType(), cardinality=(a, c, d)),
            (a, b, c),
        )


def test_common_cardinality_both_singleton() -> None:
    assert common_cardinality((), ()) == ()


def test_common_cardinality_left_singleton() -> None:
    alignment = Alignment()
    assert common_cardinality((alignment,), ()) == (alignment,)


def test_common_cardinality_right_singleton() -> None:
    alignment = Alignment()
    assert common_cardinality((), (alignment,)) == (alignment,)


def test_common_cardinality_same_alignment() -> None:
    alignment = Alignment()
    assert common_cardinality((alignment,), (alignment,)) == (alignment,)


def test_common_cardinality_nested_left_longer() -> None:
    outer_alignment = Alignment()
    inner_alignment = Alignment()
    assert common_cardinality((outer_alignment, inner_alignment), (outer_alignment,)) == (
        outer_alignment,
        inner_alignment,
    )


def test_common_cardinality_nested_right_longer() -> None:
    outer_alignment = Alignment()
    inner_alignment = Alignment()
    assert common_cardinality((outer_alignment,), (outer_alignment, inner_alignment)) == (
        outer_alignment,
        inner_alignment,
    )


def test_common_cardinality_same_nested() -> None:
    outer_alignment = Alignment()
    inner_alignment = Alignment()
    assert common_cardinality(
        (outer_alignment, inner_alignment), (outer_alignment, inner_alignment)
    ) == (outer_alignment, inner_alignment)


def test_common_cardinality_incompatible_flat() -> None:
    left_alignment = Alignment()
    right_alignment = Alignment()
    assert common_cardinality((left_alignment,), (right_alignment,)) is None


def test_common_cardinality_incompatible_nested() -> None:
    outer_alignment = Alignment()
    left_inner_alignment = Alignment()
    right_inner_alignment = Alignment()
    assert (
        common_cardinality(
            (outer_alignment, left_inner_alignment),
            (outer_alignment, right_inner_alignment),
        )
        is None
    )


def test_aggregate_cardinality_folds_all_axes_at_top_level() -> None:
    outer_alignment = Alignment()
    inner_alignment = Alignment()
    assert aggregate_cardinality((outer_alignment, inner_alignment), ()) == ()


def test_aggregate_cardinality_keeps_axes_shared_with_context() -> None:
    outer_alignment = Alignment()
    inner_alignment = Alignment()
    operand = (outer_alignment, inner_alignment)
    assert aggregate_cardinality(operand, (outer_alignment,)) == (outer_alignment,)


def test_aggregate_cardinality_keeps_only_the_shared_prefix() -> None:
    outer_alignment = Alignment()
    inner_alignment = Alignment()
    other_alignment = Alignment()
    operand = (outer_alignment, inner_alignment)
    context = (outer_alignment, other_alignment)
    assert aggregate_cardinality(operand, context) == (outer_alignment,)


def test_aggregate_cardinality_folds_operand_unrelated_to_context() -> None:
    assert aggregate_cardinality((Alignment(),), (Alignment(),)) == ()


def test_aggregate_cardinality_rejects_operand_at_context() -> None:
    alignment = Alignment()
    assert aggregate_cardinality((alignment,), (alignment,)) is None


def test_aggregate_cardinality_rejects_singleton_operand() -> None:
    assert aggregate_cardinality((), ()) is None
