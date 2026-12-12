from nql.types.alignments import (
    alignments_of,
    first_lists,
    with_fresh_first_lists,
)
from nql.types.cardinality import Alignment, Axis, Minted
from nql.types.default_catalog import INT
from nql.types.element import FieldDef, StructType
from nql.types.type import NqlType, cardinality_of, wrap
from tests.catalogs import table_alignment


def test_alignments_of_reads_axes_then_struct_fields() -> None:
    outer = Axis(table_alignment(), optional=False)
    inner = Axis(table_alignment(), optional=True)
    rows = wrap(
        (outer,),
        NqlType(
            StructType(fields=(FieldDef("xs", wrap((inner,), NqlType(INT, optional=False))),)),
            optional=False,
        ),
    )
    assert alignments_of(rows) == [outer.alignment, inner.alignment]


def _axis(*, optional: bool = False) -> Axis:
    return Axis(table_alignment(), optional=optional)


def _ints(*cardinality: Axis, optional: bool = False) -> NqlType:
    return wrap(cardinality, NqlType(INT, optional=optional))


def _struct_type(*cardinality: Axis, optional: bool = False, **fields: NqlType) -> NqlType:
    return wrap(
        cardinality,
        NqlType(
            StructType(fields=tuple(FieldDef(name, t) for name, t in fields.items())),
            optional=optional,
        ),
    )


def _first_alignments(nql_type: NqlType) -> list[Alignment]:
    return [cardinality_of(first)[0].alignment for first in first_lists(nql_type)]


def test_a_list_is_its_own_first_list() -> None:
    a, b = _axis(optional=True), _axis()
    assert first_lists(_ints(a, b)) == [_ints(a, b)]
    assert first_lists(_ints()) == []
    fresh = with_fresh_first_lists(_ints(a, b), Minted.PICKED)
    assert cardinality_of(fresh)[0].alignment.origin is Minted.PICKED
    assert cardinality_of(fresh)[0].optional
    assert cardinality_of(fresh)[1] == b  # the inner axis keeps its alignment and flag


def test_a_struct_has_a_first_list_on_each_path() -> None:
    xs, ys, inner = _axis(), _axis(), _axis()
    lists = _struct_type(
        xs=_ints(xs, inner),
        info=_struct_type(optional=True, ys=_ints(ys)),
        rows=_struct_type(xs, deep=_ints(ys)),
        n=_ints(),
    )
    # One per list: `xs` and `rows` share an alignment.
    assert _first_alignments(lists) == [xs.alignment, ys.alignment, xs.alignment]
    fresh = with_fresh_first_lists(lists, Minted.PICKED)
    new_xs, new_ys, new_rows = _first_alignments(fresh)
    assert new_xs is new_rows
    assert new_xs is not new_ys
    for alignment in (new_xs, new_ys):
        assert alignment.origin is Minted.PICKED
        assert alignment not in (xs.alignment, ys.alignment)
    # What is inside a first list keeps its alignments.
    assert fresh == _struct_type(
        xs=_ints(Axis(new_xs, optional=False), inner),
        info=_struct_type(optional=True, ys=_ints(Axis(new_ys, optional=False))),
        rows=_struct_type(Axis(new_xs, optional=False), deep=_ints(ys)),
        n=_ints(),
    )
