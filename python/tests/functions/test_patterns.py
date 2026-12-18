from nql.functions.default_catalog import T
from nql.functions.patterns import (
    ListPattern,
    Match,
    OptionalPattern,
    TypePattern,
    TypeVariable,
    apply_substitution,
    converted_type,
    match,
    variables_of,
)
from nql.types.cardinality import Alignment, CatalogEntry
from nql.types.default_catalog import FLOAT, INT, TEXT, TYPE_CATALOG
from nql.types.element import FieldDef, ListType, PrimitiveType, StructType
from nql.types.type import NqlType

U = TypeVariable("U")


ROWS = Alignment(CatalogEntry("rows"))
OTHER = Alignment(CatalogEntry("other"))


def _prim(primitive: PrimitiveType, *, optional: bool = False) -> NqlType:
    return NqlType(primitive, optional=optional)


def _list(item: NqlType, *, optional: bool = False, alignment: Alignment = ROWS) -> NqlType:
    return NqlType(ListType(alignment, item), optional=optional)


def _matched(patterns: tuple[TypePattern, ...], *arguments: NqlType) -> Match:
    matched = match(patterns, arguments, TYPE_CATALOG)
    assert matched is not None
    return matched


def _conversion_targets(matched: Match) -> list[object]:
    return [None if c is None else c.target for c in matched.conversions]


# --- structure agrees exactly, apart from alignments -------------------------


def test_a_primitive_pattern_matches_the_same_primitive() -> None:
    matched = _matched((INT,), _prim(INT))
    assert matched.substitution == {}
    assert matched.conversions == (None,)


def test_a_primitive_pattern_matches_no_other_primitive_that_does_not_convert() -> None:
    assert match((INT,), (_prim(TEXT),), TYPE_CATALOG) is None
    assert match((FLOAT,), (_prim(TEXT),), TYPE_CATALOG) is None


def test_a_primitive_pattern_matches_a_struct_or_list_of_no_kind() -> None:
    struct = NqlType(StructType((FieldDef("a", _prim(INT)),)), optional=False)
    assert match((INT,), (struct,), TYPE_CATALOG) is None
    assert match((INT,), (_list(_prim(INT)),), TYPE_CATALOG) is None


def test_a_primitive_pattern_matches_no_optional_primitive() -> None:
    assert match((INT,), (_prim(INT, optional=True),), TYPE_CATALOG) is None


def test_a_list_pattern_matches_a_list_whatever_its_alignment() -> None:
    assert match((ListPattern(INT),), (_list(_prim(INT)),), TYPE_CATALOG) is not None
    other = _list(_prim(INT), alignment=OTHER)
    assert match((ListPattern(INT),), (other,), TYPE_CATALOG) is not None


def test_a_list_pattern_matches_no_optional_list() -> None:
    assert (
        match(
            (ListPattern(INT),),
            (_list(_prim(INT), optional=True),),
            TYPE_CATALOG,
        )
        is None
    )
    assert match((ListPattern(T),), (_list(_prim(INT), optional=True),), TYPE_CATALOG) is None


def test_a_list_pattern_matches_no_item_of_another_structure() -> None:
    assert (
        match(
            (ListPattern(INT),),
            (_list(_prim(INT, optional=True)),),
            TYPE_CATALOG,
        )
        is None
    )
    assert match((ListPattern(INT),), (_list(_list(_prim(INT))),), TYPE_CATALOG) is None
    assert match((ListPattern(INT),), (_prim(INT),), TYPE_CATALOG) is None


def test_a_list_pattern_matches_nested_lists() -> None:
    nested = _list(_list(_prim(INT)))
    assert match((ListPattern(ListPattern(INT)),), (nested,), TYPE_CATALOG) is not None


# --- a variable takes the whole type -----------------------------------------


def test_a_variable_takes_the_whole_type_it_meets() -> None:
    optional_int = _prim(INT, optional=True)
    assert _matched((T,), optional_int).substitution == {T: optional_int}
    assert _matched((T,), _list(optional_int)).substitution == {T: _list(optional_int)}


def test_a_variable_takes_the_alignments_it_meets() -> None:
    inner = _list(_prim(INT), alignment=OTHER)
    outer = _list(inner)
    assert _matched((ListPattern(T),), outer).substitution == {T: inner}


def test_a_variable_in_a_list_takes_an_optional_item() -> None:
    optional_item = _prim(INT, optional=True)
    assert _matched((ListPattern(T),), _list(optional_item)).substitution == {T: optional_item}


def test_a_variable_in_each_pattern_takes_its_argument() -> None:
    matched = _matched((T, ListPattern(U)), _prim(TEXT), _list(_prim(INT)))
    assert matched.substitution == {T: _prim(TEXT), U: _prim(INT)}


# --- implicit conversions ----------------------------------------------------


def test_an_element_primitive_matches_where_an_implicit_conversion_is_declared() -> None:
    matched = _matched((FLOAT,), _prim(INT))
    assert _conversion_targets(matched) == [FLOAT]


def test_an_item_primitive_matches_by_conversion_too() -> None:
    matched = _matched((ListPattern(FLOAT),), _list(_prim(INT)))
    assert _conversion_targets(matched) == [FLOAT]


def test_no_conversion_is_declared_from_float_to_int() -> None:
    assert match((INT,), (_prim(FLOAT),), TYPE_CATALOG) is None


def test_an_optional_item_is_not_converted() -> None:
    assert (
        match(
            (ListPattern(FLOAT),),
            (_list(_prim(INT, optional=True)),),
            TYPE_CATALOG,
        )
        is None
    )


def test_a_variable_never_converts() -> None:
    assert _conversion_targets(_matched((ListPattern(T),), _list(_prim(INT)))) == [None]


def test_the_conversions_are_per_argument() -> None:
    matched = _matched((FLOAT, FLOAT), _prim(INT), _prim(FLOAT))
    assert _conversion_targets(matched) == [FLOAT, None]


def test_converted_type_replaces_the_primitive_under_the_lists_and_keeps_their_alignments() -> None:
    conversion = TYPE_CATALOG.conversion(INT, FLOAT)
    assert conversion is not None
    argument = _list(_list(_prim(INT), alignment=OTHER))
    assert converted_type(argument, conversion) == _list(_list(_prim(FLOAT), alignment=OTHER))
    assert converted_type(_prim(INT), conversion) == _prim(FLOAT)


# --- applying a substitution -------------------------------------------------


def test_a_primitive_result_is_the_primitive_with_its_optionality() -> None:
    assert apply_substitution(INT, {}) == _prim(INT)
    assert apply_substitution(OptionalPattern(INT), {}) == _prim(INT, optional=True)


def test_a_variable_result_is_its_type() -> None:
    optional_list = _list(_prim(INT), optional=True)
    assert apply_substitution(T, {T: optional_list}) == optional_list


# --- what a pattern holds ----------------------------------------------------


def test_variables_of_a_pattern() -> None:
    assert variables_of(INT) == ()
    assert variables_of(ListPattern(T)) == (T,)
    assert variables_of(ListPattern(ListPattern(INT))) == ()
