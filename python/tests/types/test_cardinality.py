from nql.types.cardinality import Alignment, Axis, same_cardinality


def test_same_cardinality_compares_axes_by_position() -> None:
    a, b = Axis(Alignment(), optional=False), Axis(Alignment(), optional=False)
    assert same_cardinality((a, b), (a, b))
    assert same_cardinality((), ())
    assert not same_cardinality((a, b), (b, a))
    assert not same_cardinality((a,), (a, a))
    assert not same_cardinality((a,), (Axis(Alignment(), optional=False),))


def test_same_cardinality_compares_whether_lists_may_be_null() -> None:
    alignment = Alignment()
    assert not same_cardinality(
        (Axis(alignment, optional=False),), (Axis(alignment, optional=True),)
    )
