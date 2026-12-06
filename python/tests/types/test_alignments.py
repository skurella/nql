from nql.types.alignments import (
    alignments_of,
    fresh_renaming,
    with_fresh_first_list,
    with_renamed_alignments,
)
from nql.types.cardinality import Alignment, Axis, Minted
from nql.types.default_catalog import INT
from nql.types.element import FieldDef, StructType
from nql.types.type import NqlType, same_type
from tests.catalogs import table_alignment


def test_alignments_of_reads_axes_then_struct_fields() -> None:
    outer = Axis(table_alignment(), optional=False)
    inner = Axis(table_alignment(), optional=True)
    rows = NqlType(
        StructType(fields=(FieldDef("xs", NqlType(INT, (inner,), optional=False)),)),
        (outer,),
        optional=False,
    )
    assert alignments_of(rows) == [outer.alignment, inner.alignment]


def _axis(*, optional: bool = False) -> Axis:
    return Axis(table_alignment(), optional=optional)


def _picked(*, optional: bool = False) -> Axis:
    return Axis(Alignment(Minted.PICKED), optional=optional)


def _ints(*cardinality: Axis, optional: bool = False) -> NqlType:
    return NqlType(INT, cardinality, optional=optional)


def _struct_type(*cardinality: Axis, optional: bool = False, **fields: NqlType) -> NqlType:
    return NqlType(
        StructType(fields=tuple(FieldDef(name, t) for name, t in fields.items())),
        cardinality,
        optional=optional,
    )


def _field(t: NqlType, name: str) -> NqlType:
    assert isinstance(t.element, StructType)
    return t.element.get_field(name).field_type


def test_a_list_gets_a_fresh_first_axis_and_keeps_the_rest() -> None:
    a, b = _axis(optional=True), _axis()
    fresh = with_fresh_first_list(_ints(a, b), Minted.PICKED, {})
    first = fresh.cardinality[0]
    assert first.alignment.origin is Minted.PICKED
    assert first.optional
    assert fresh.cardinality[1] is b


def test_a_struct_gets_a_fresh_first_list_on_each_path() -> None:
    xs, ys, inner = _axis(), _axis(), _axis()
    lists = _struct_type(
        xs=_ints(xs, inner), info=_struct_type(optional=True, ys=_ints(ys)), zs=_ints(xs)
    )
    fresh = with_fresh_first_list(lists, Minted.PICKED, {})
    fresh_xs = _field(fresh, "xs").cardinality
    fresh_ys = _field(_field(fresh, "info"), "ys").cardinality[0].alignment
    assert fresh_xs[0].alignment.origin is Minted.PICKED
    assert fresh_xs[1].alignment is inner.alignment
    assert fresh_ys.origin is Minted.PICKED
    assert fresh_ys is not fresh_xs[0].alignment
    # Lists that shared an alignment share the fresh one.
    assert _field(fresh, "zs").cardinality[0].alignment is fresh_xs[0].alignment
    assert _field(fresh, "info").optional


def _same_up_to_fresh(expected: NqlType, actual: NqlType, kept: list[Alignment]) -> bool:
    renaming = fresh_renaming(expected, actual, kept)
    if renaming is None:
        return False
    return same_type(with_renamed_alignments(actual, renaming), expected)


def test_a_type_built_again_is_the_same_up_to_its_fresh_alignments() -> None:
    xs, ys, inner = _axis(), _axis(), _axis()
    lists = _struct_type(xs=_ints(xs, inner), ys=_ints(ys), zs=_ints(xs))
    kept = [xs.alignment, ys.alignment, inner.alignment]
    expected = with_fresh_first_list(lists, Minted.PICKED, {})
    actual = with_fresh_first_list(lists, Minted.PICKED, {})
    assert _same_up_to_fresh(expected, actual, kept)


def test_a_type_with_other_alignments_is_not_the_same_up_to_its_fresh_ones() -> None:
    xs, ys, inner = _axis(), _axis(), _axis()
    expected = with_fresh_first_list(
        _struct_type(xs=_ints(xs, inner), ys=_ints(ys)), Minted.PICKED, {}
    )
    kept = [xs.alignment, ys.alignment, inner.alignment]
    shared = _picked()
    for actual in [
        # A list keeps its old alignment.
        _struct_type(xs=_ints(xs, inner), ys=_ints(_picked())),
        # Two fresh lists become one.
        _struct_type(xs=_ints(shared, inner), ys=_ints(shared)),
        # A kept axis renamed.
        _struct_type(xs=_ints(_picked(), _picked()), ys=_ints(_picked())),
        # A fresh list that may now be null.
        _struct_type(xs=_ints(_picked(optional=True), inner), ys=_ints(_picked())),
        # A fresh alignment minted as a filter's rows.
        _struct_type(
            xs=_ints(_picked(), inner), ys=_ints(Axis(Alignment(Minted.ROWS), optional=False))
        ),
        # The element made optional.
        _struct_type(xs=_ints(_picked(), inner), ys=_ints(_picked()), optional=True),
    ]:
        assert not _same_up_to_fresh(expected, actual, kept)
    # A fresh alignment that is kept.
    kept_picked = _picked()
    assert not _same_up_to_fresh(
        with_fresh_first_list(_ints(_axis()), Minted.PICKED, {}),
        _ints(kept_picked),
        [kept_picked.alignment],
    )
    # One fresh list becomes two.
    one = with_fresh_first_list(_struct_type(xs=_ints(xs), ys=_ints(xs)), Minted.PICKED, {})
    assert not _same_up_to_fresh(
        one, _struct_type(xs=_ints(_picked()), ys=_ints(_picked())), [xs.alignment]
    )
