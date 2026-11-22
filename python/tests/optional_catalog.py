"""A catalog with optional values, for the tests of optional types."""

from nql.catalog import SchemaCatalog
from nql.types import (
    Alignment,
    BoolType,
    FieldDef,
    FloatType,
    IntType,
    NqlType,
    StructType,
    TextType,
    optional_type,
)

__test__ = False


def _struct(**fields: NqlType) -> StructType:
    return StructType(fields=tuple(FieldDef(name, t) for name, t in fields.items()))


def build_optional_catalog() -> SchemaCatalog:
    catalog = SchemaCatalog()
    int_ = NqlType(IntType())
    text = NqlType(TextType())
    list_of_int = NqlType(IntType(), (Alignment(),))

    catalog.register("mark", optional_type(int_), None)
    catalog.register("five", optional_type(int_), 5)
    catalog.register("price", optional_type(NqlType(FloatType())), 9.5)
    catalog.register("flag", optional_type(NqlType(BoolType())), None)
    catalog.register("r", optional_type(NqlType(_struct(f=int_))), None)
    catalog.register("r5", optional_type(NqlType(_struct(f=int_))), {"f": 5})
    catalog.register(
        "s",
        optional_type(NqlType(_struct(g=optional_type(int_), marks=list_of_int))),
        {"g": None, "marks": [1, 2]},
    )
    catalog.register(
        "s_null",
        optional_type(
            NqlType(_struct(g=optional_type(int_), marks=NqlType(IntType(), (Alignment(),))))
        ),
        None,
    )

    # `rows = [{f: 5}, null, {f: -1}]`, a list of optional structs.
    catalog.register(
        "rows",
        NqlType(_struct(f=int_), (Alignment(),), (False, True)),
        [{"f": 5}, None, {"f": -1}],
    )
    # `marks = [6, null, 8]`, a list of optional ints.
    catalog.register("marks", NqlType(IntType(), (Alignment(),), (False, True)), [6, None, 8])
    catalog.register("xs", NqlType(IntType(), (Alignment(),)), [1, 2, 3])
    catalog.register("ys", optional_type(NqlType(IntType(), (Alignment(),))), None)
    catalog.register("zs", optional_type(NqlType(IntType(), (Alignment(),))), [1, 2])
    catalog.register("empty_zs", optional_type(NqlType(IntType(), (Alignment(),))), [])
    # A list of optional lists.
    catalog.register(
        "nested",
        NqlType(IntType(), (Alignment(), Alignment()), (False, True, False)),
        [[1, 2], None, []],
    )

    marks_field = NqlType(IntType(), (Alignment(),), (False, True))
    transcript = optional_type(NqlType(_struct(marks=marks_field)))
    catalog.register("transcript", transcript, None)
    catalog.register(
        "transcripts",
        NqlType(_struct(marks=marks_field), (Alignment(),), (False, True)),
        [None, {"marks": []}, {"marks": [None, 8]}],
    )

    address = optional_type(NqlType(_struct(city=text)))
    catalog.register(
        "customer",
        optional_type(NqlType(_struct(address=address))),
        {"address": None},
    )
    catalog.register(
        "people",
        NqlType(
            _struct(
                name=text,
                age=optional_type(int_),
                address=address,
                scores=optional_type(NqlType(IntType(), (Alignment(),))),
            ),
            (Alignment(),),
        ),
        [
            {"name": "Ada", "age": 36, "address": {"city": "London"}, "scores": [3, 4]},
            {"name": "Bo", "age": None, "address": None, "scores": None},
            {"name": "Cy", "age": 20, "address": {"city": "Paris"}, "scores": []},
        ],
    )
    return catalog
