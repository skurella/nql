"""A catalog with optional values, for the tests of optional types."""

from nql.catalog import SchemaCatalog
from nql.types import (
    BoolType,
    ElementType,
    FieldDef,
    FloatType,
    IntType,
    NqlType,
    StructType,
    TextType,
)
from nql.types.cardinality import Alignment, Axis, CatalogEntry

__test__ = False


def _single(element: ElementType, *, optional: bool) -> NqlType:
    return NqlType(element, (), optional=optional)


def _list(element: ElementType, *axes_optional: bool, element_optional: bool) -> NqlType:
    """A list nested once per entry of `axes_optional`, each saying whether
    the list along that axis may be null."""
    axes = tuple(
        Axis(Alignment(CatalogEntry("optional")), optional=optional) for optional in axes_optional
    )
    return NqlType(element, axes, optional=element_optional)


def _struct(**fields: NqlType) -> StructType:
    return StructType(fields=tuple(FieldDef(name, t) for name, t in fields.items()))


def build_optional_catalog() -> SchemaCatalog:
    catalog = SchemaCatalog()
    int_ = _single(IntType(), optional=False)
    optional_int = _single(IntType(), optional=True)
    text = _single(TextType(), optional=False)

    # Single values.
    catalog.register("mark", optional_int, None)
    catalog.register("five", optional_int, 5)
    catalog.register("price", _single(FloatType(), optional=True), 9.5)
    catalog.register("flag", _single(BoolType(), optional=True), None)
    catalog.register("r", _single(_struct(f=int_), optional=True), None)
    catalog.register("r5", _single(_struct(f=int_), optional=True), {"f": 5})
    s_struct = _struct(g=optional_int, marks=_list(IntType(), False, element_optional=False))
    catalog.register("s", _single(s_struct, optional=True), {"g": None, "marks": [1, 2]})
    catalog.register("s_null", _single(s_struct, optional=True), None)

    # `rows = [{f: 5}, null, {f: -1}]`, a list of optional structs.
    catalog.register(
        "rows", _list(_struct(f=int_), False, element_optional=True), [{"f": 5}, None, {"f": -1}]
    )
    # `marks = [6, null, 8]`, a list of optional ints.
    catalog.register("marks", _list(IntType(), False, element_optional=True), [6, None, 8])
    catalog.register("xs", _list(IntType(), False, element_optional=False), [1, 2, 3])
    # Optional lists.
    catalog.register("ys", _list(IntType(), True, element_optional=False), None)
    catalog.register("zs", _list(IntType(), True, element_optional=False), [1, 2])
    catalog.register("empty_zs", _list(IntType(), True, element_optional=False), [])
    catalog.register("grid", _list(IntType(), True, False, element_optional=False), [[1], [2, 3]])
    catalog.register("opt_rows", _list(_struct(k=int_), True, element_optional=False), [{"k": 1}])
    # Lists of optional lists.
    catalog.register(
        "nested", _list(IntType(), False, True, element_optional=False), [[1, 2], None, []]
    )
    catalog.register(
        "deep",
        _list(IntType(), False, False, True, element_optional=False),
        [[[1], None], [None, [2, 3]], []],
    )

    # `transcript: {marks: list(int?)}?` and a list of such transcripts.
    transcript_struct = _struct(marks=_list(IntType(), False, element_optional=True))
    catalog.register("transcript", _single(transcript_struct, optional=True), None)
    catalog.register(
        "transcripts",
        _list(transcript_struct, False, element_optional=True),
        [None, {"marks": []}, {"marks": [None, 8]}],
    )

    address = _single(_struct(city=text), optional=True)
    catalog.register(
        "customer", _single(_struct(address=address), optional=True), {"address": None}
    )
    catalog.register(
        "people",
        _list(
            _struct(
                name=text,
                age=optional_int,
                address=address,
                scores=_list(IntType(), True, element_optional=False),
            ),
            False,
            element_optional=False,
        ),
        [
            {"name": "Ada", "age": 36, "address": {"city": "London"}, "scores": [3, 4]},
            {"name": "Bo", "age": None, "address": None, "scores": None},
            {"name": "Cy", "age": 20, "address": {"city": "Paris"}, "scores": []},
        ],
    )
    return catalog
