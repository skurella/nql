from nql.types.alignments import alignments_of, join_optional
from nql.types.cardinality import Axis, Minted, has_alignment
from nql.types.default_catalog import INT
from nql.types.element import FieldDef, StructType
from nql.types.type import NqlType, same_type_apart_from_alignments
from tests.catalogs import table_alignment


def _ints_in(name: str, *, list_optional: bool, element_optional: bool) -> NqlType:
    """A struct whose one field `name` is a list of ints with a catalog alignment."""
    field_type = NqlType(
        INT, (Axis(table_alignment(), optional=list_optional),), optional=element_optional
    )
    return NqlType(StructType(fields=(FieldDef(name, field_type),)), optional=False)


def test_join_optional_is_optional_where_one_is_with_fresh_alignments() -> None:
    a = _ints_in("xs", list_optional=False, element_optional=True)
    b = _ints_in("xs", list_optional=True, element_optional=False)
    joined = join_optional([a, b], Minted.LITERAL)
    assert same_type_apart_from_alignments(
        joined, _ints_in("xs", list_optional=True, element_optional=True)
    )
    for alignment in alignments_of(joined):
        assert alignment.origin is Minted.LITERAL
        assert not has_alignment((*_axes_of(a), *_axes_of(b)), alignment)


def _axes_of(nql_type: NqlType) -> tuple[Axis, ...]:
    struct = nql_type.element
    assert isinstance(struct, StructType)
    return struct.fields[0].field_type.cardinality
