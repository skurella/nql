"""The catalogs the tests run queries on. Each `build_*_catalog` takes no
arguments and builds its catalog once. A `Catalog` gives one a name; each
family and equivalence list in tests/queries.py holds the `Catalog` its
queries run on, and `CATALOGS` finds one by name."""

from collections.abc import Callable
from dataclasses import dataclass
from functools import cache

from nql.catalog import SchemaCatalog
from nql.types.cardinality import Alignment, CatalogEntry
from nql.types.default_catalog import FLOAT, INT, TEXT
from nql.types.element import BOOL, ElementType, FieldDef, ListType, StructType
from nql.types.type import NqlType

__test__ = False


def table_alignment() -> Alignment:
    """The alignment of a catalog table, for tests that build types by hand."""
    return Alignment(CatalogEntry("table"))


@dataclass(frozen=True)
class CatalogAlignments:
    students: Alignment
    staff: Alignment
    courses: Alignment
    lectures: Alignment
    labs: Alignment
    results: Alignment
    degrees: Alignment
    years: Alignment
    modules: Alignment


@cache
def university_alignments() -> CatalogAlignments:
    """The alignments of the university catalog's lists."""
    return CatalogAlignments(
        students=Alignment(CatalogEntry("students")),
        staff=Alignment(CatalogEntry("staff")),
        courses=Alignment(CatalogEntry("courses")),
        lectures=Alignment(CatalogEntry("courses.lectures")),
        labs=Alignment(CatalogEntry("courses.labs")),
        results=Alignment(CatalogEntry("results")),
        degrees=Alignment(CatalogEntry("degrees")),
        years=Alignment(CatalogEntry("degrees.years")),
        modules=Alignment(CatalogEntry("degrees.years.modules")),
    )


@cache
def build_university_catalog() -> SchemaCatalog:
    """Students, courses, staff, degrees and results: the catalog most queries
    run on. Built once; every caller shares it."""
    alignments = university_alignments()
    catalog = SchemaCatalog()

    catalog.register("department", NqlType(TEXT, optional=False), "Electronic Engineering")
    catalog.register(
        "term",
        NqlType(
            StructType(
                fields=(
                    FieldDef("name", NqlType(TEXT, optional=False)),
                    FieldDef("weeks", NqlType(INT, optional=False)),
                )
            ),
            optional=False,
        ),
        {"name": "Spring 2026", "weeks": 12},
    )
    catalog.register(
        "grading",
        NqlType(
            StructType(
                fields=(
                    FieldDef("pass_mark", NqlType(INT, optional=False)),
                    FieldDef("distinction_mark", NqlType(INT, optional=False)),
                )
            ),
            optional=False,
        ),
        {"pass_mark": 50, "distinction_mark": 70},
    )

    catalog.register(
        "students",
        NqlType(
            ListType(
                alignments.students,
                NqlType(
                    StructType(
                        fields=(
                            FieldDef("name", NqlType(TEXT, optional=False)),
                            FieldDef("cohort", NqlType(INT, optional=False)),
                        )
                    ),
                    optional=False,
                ),
            ),
            optional=False,
        ),
        [
            {"name": "Ada", "cohort": 2024},
            {"name": "Grace", "cohort": 2023},
            {"name": "Katherine", "cohort": 2024},
        ],
    )

    catalog.register(
        "staff",
        NqlType(
            ListType(
                alignments.staff,
                NqlType(
                    StructType(
                        fields=(
                            FieldDef("name", NqlType(TEXT, optional=False)),
                            FieldDef("title", NqlType(TEXT, optional=False)),
                        )
                    ),
                    optional=False,
                ),
            ),
            optional=False,
        ),
        [
            {"name": "Nyquist", "title": "Professor"},
            {"name": "Shannon", "title": "Professor"},
            {"name": "Mead", "title": "Lecturer"},
        ],
    )

    lecture_type = NqlType(
        ListType(
            alignments.lectures,
            NqlType(
                StructType(
                    fields=(
                        FieldDef("week", NqlType(INT, optional=False)),
                        FieldDef("title", NqlType(TEXT, optional=False)),
                    )
                ),
                optional=False,
            ),
        ),
        optional=False,
    )
    lab_type = NqlType(
        ListType(
            alignments.labs,
            NqlType(
                StructType(
                    fields=(
                        FieldDef("week", NqlType(INT, optional=False)),
                        FieldDef("room", NqlType(TEXT, optional=False)),
                    )
                ),
                optional=False,
            ),
        ),
        optional=False,
    )
    catalog.register(
        "courses",
        NqlType(
            ListType(
                alignments.courses,
                NqlType(
                    StructType(
                        fields=(
                            FieldDef("title", NqlType(TEXT, optional=False)),
                            FieldDef("staff_name", NqlType(TEXT, optional=False)),
                            FieldDef("lectures", lecture_type),
                            FieldDef("labs", lab_type),
                        )
                    ),
                    optional=False,
                ),
            ),
            optional=False,
        ),
        [
            {
                "title": "Signals and Systems",
                "staff_name": "Nyquist",
                "lectures": [
                    {"week": 1, "title": "Continuous-Time Signals"},
                    {"week": 2, "title": "Fourier Series"},
                    {"week": 3, "title": "Laplace Transforms"},
                ],
                "labs": [
                    {"week": 1, "room": "Analog Lab"},
                    {"week": 2, "room": "Signals Lab"},
                ],
            },
            {
                "title": "Information Theory",
                "staff_name": "Shannon",
                "lectures": [
                    {"week": 1, "title": "Entropy"},
                    {"week": 2, "title": "Mutual Information"},
                    {"week": 3, "title": "Channel Capacity"},
                ],
                "labs": [
                    {"week": 1, "room": "Comms Lab"},
                    {"week": 2, "room": "Networks Lab"},
                ],
            },
            {
                "title": "VLSI Design",
                "staff_name": "Mead",
                "lectures": [
                    {"week": 1, "title": "CMOS Logic"},
                    {"week": 2, "title": "Layout"},
                    {"week": 3, "title": "Timing"},
                ],
                "labs": [
                    {"week": 1, "room": "Clean Room"},
                    {"week": 2, "room": "CAD Lab"},
                ],
            },
        ],
    )

    catalog.register(
        "results",
        NqlType(
            ListType(
                alignments.results,
                NqlType(
                    StructType(
                        fields=(
                            FieldDef("student_name", NqlType(TEXT, optional=False)),
                            FieldDef("course_title", NqlType(TEXT, optional=False)),
                            FieldDef("grade", NqlType(INT, optional=False)),
                        )
                    ),
                    optional=False,
                ),
            ),
            optional=False,
        ),
        [
            {"student_name": "Ada", "course_title": "Signals and Systems", "grade": 91},
            {"student_name": "Grace", "course_title": "Information Theory", "grade": 88},
            {"student_name": "Katherine", "course_title": "VLSI Design", "grade": 94},
            {"student_name": "Ada", "course_title": "Information Theory", "grade": 89},
        ],
    )

    # Three levels of nesting, for nested lists and `flatten`. Includes a
    # year with no modules and a degree with no years.
    module_type = NqlType(
        ListType(
            alignments.modules,
            NqlType(
                StructType(
                    fields=(
                        FieldDef("code", NqlType(TEXT, optional=False)),
                        FieldDef("credits", NqlType(INT, optional=False)),
                    )
                ),
                optional=False,
            ),
        ),
        optional=False,
    )
    year_type = NqlType(
        ListType(
            alignments.years,
            NqlType(
                StructType(
                    fields=(
                        FieldDef("year", NqlType(INT, optional=False)),
                        FieldDef("modules", module_type),
                    )
                ),
                optional=False,
            ),
        ),
        optional=False,
    )
    catalog.register(
        "degrees",
        NqlType(
            ListType(
                alignments.degrees,
                NqlType(
                    StructType(
                        fields=(
                            FieldDef("name", NqlType(TEXT, optional=False)),
                            FieldDef("years", year_type),
                        )
                    ),
                    optional=False,
                ),
            ),
            optional=False,
        ),
        [
            {
                "name": "MEng Electronic Engineering",
                "years": [
                    {
                        "year": 1,
                        "modules": [
                            {"code": "EE101", "credits": 15},
                            {"code": "EE102", "credits": 30},
                        ],
                    },
                    {"year": 2, "modules": [{"code": "EE201", "credits": 20}]},
                ],
            },
            {
                "name": "BEng Electrical Engineering",
                "years": [
                    {"year": 1, "modules": [{"code": "EE103", "credits": 15}]},
                    {"year": 2, "modules": []},
                ],
            },
            {"name": "MSc Communications", "years": []},
        ],
    )

    return catalog


# The optional catalog.


def _single(element: ElementType, *, optional: bool) -> NqlType:
    return NqlType(element, optional=optional)


def _list(
    element: ElementType, *axes_optional: bool, element_optional: bool, entry: str = "optional"
) -> NqlType:
    """A list nested once per entry of `axes_optional`, outermost first, each
    saying whether the list at that level may be null. `entry` is the path
    of the `CatalogEntry` the alignments belong to."""
    nql_type = NqlType(element, optional=element_optional)
    for optional in reversed(axes_optional):
        nql_type = NqlType(ListType(Alignment(CatalogEntry(entry)), nql_type), optional=optional)
    return nql_type


def _struct(**fields: NqlType) -> StructType:
    return StructType(fields=tuple(FieldDef(name, t) for name, t in fields.items()))


@cache
def build_optional_catalog() -> SchemaCatalog:
    """Optional values and nulls, for the queries on optional types
    (docs/language/optional-values.md). Built once; every caller shares it."""
    catalog = SchemaCatalog()
    int_ = _single(INT, optional=False)
    optional_int = _single(INT, optional=True)
    text = _single(TEXT, optional=False)

    # Single values.
    catalog.register("mark", optional_int, None)
    catalog.register("five", optional_int, 5)
    catalog.register("price", _single(FLOAT, optional=True), 9.5)
    catalog.register("flag", _single(BOOL, optional=True), None)
    catalog.register("r", _single(_struct(f=int_), optional=True), None)
    catalog.register("r5", _single(_struct(f=int_), optional=True), {"f": 5})
    s_struct = _struct(g=optional_int, marks=_list(INT, False, element_optional=False))
    catalog.register("s", _single(s_struct, optional=True), {"g": None, "marks": [1, 2]})
    catalog.register("s_null", _single(s_struct, optional=True), None)

    # `rows = [{f: 5}, null, {f: -1}]`, a list of optional structs.
    catalog.register(
        "rows", _list(_struct(f=int_), False, element_optional=True), [{"f": 5}, None, {"f": -1}]
    )
    # `marks = [6, null, 8]`, a list of optional ints.
    catalog.register("marks", _list(INT, False, element_optional=True), [6, None, 8])
    catalog.register("xs", _list(INT, False, element_optional=False), [1, 2, 3])
    # Optional lists.
    catalog.register("ys", _list(INT, True, element_optional=False), None)
    catalog.register("zs", _list(INT, True, element_optional=False), [1, 2])
    catalog.register("empty_zs", _list(INT, True, element_optional=False), [])
    catalog.register("grid", _list(INT, True, False, element_optional=False), [[1], [2, 3]])
    catalog.register("opt_rows", _list(_struct(k=int_), True, element_optional=False), [{"k": 1}])
    # Lists of optional lists.
    catalog.register("nested", _list(INT, False, True, element_optional=False), [[1, 2], None, []])
    catalog.register(
        "deep",
        _list(INT, False, False, True, element_optional=False),
        [[[1], None], [None, [2, 3]], []],
    )

    # `transcript: {marks: list(int?)}?` and a list of such transcripts.
    transcript_struct = _struct(marks=_list(INT, False, element_optional=True))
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
                scores=_list(INT, True, element_optional=False),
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

    # Transactions to sort: ties on `account` and `amount`, out of `ts` order.
    transaction = _struct(ts=int_, account=text, amount=int_)
    catalog.register(
        "transactions",
        _list(transaction, False, element_optional=False),
        [
            {"ts": 3, "account": "A", "amount": -30},
            {"ts": 1, "account": "A", "amount": 100},
            {"ts": 4, "account": "B", "amount": 20},
            {"ts": 2, "account": "B", "amount": 50},
            {"ts": 5, "account": "A", "amount": 20},
        ],
    )
    # Accounts whose entries differ in number, one with none; ties on `n`.
    entry = _struct(n=optional_int, tag=text)
    catalog.register(
        "accounts",
        _list(
            _struct(name=text, entries=_list(entry, False, element_optional=False)),
            False,
            element_optional=False,
        ),
        [
            {
                "name": "C",
                "entries": [
                    {"n": 2, "tag": "x"},
                    {"n": None, "tag": "y"},
                    {"n": 1, "tag": "z"},
                    {"n": 2, "tag": "w"},
                ],
            },
            {"name": "A", "entries": []},
            {"name": "B", "entries": [{"n": 9, "tag": "v"}]},
        ],
    )
    return catalog


# The casts catalog.


@cache
def build_casts_catalog() -> SchemaCatalog:
    """Ints, floats and optional values mixed, for the queries on implicit and
    explicit casts. Built once; every caller shares it."""
    catalog = SchemaCatalog()
    int_ = _single(INT, optional=False)
    optional_int = _single(INT, optional=True)
    float_ = _single(FLOAT, optional=False)
    text = _single(TEXT, optional=False)

    catalog.register(
        "rows",
        _list(
            _struct(name=text, mark=int_, weight=float_, bonus=optional_int, code=text),
            False,
            element_optional=False,
            entry="casts",
        ),
        [
            {"name": "Ann", "mark": 7, "weight": 0.5, "bonus": 2, "code": "12"},
            {"name": "Bob", "mark": 8, "weight": 1.5, "bonus": None, "code": "x"},
        ],
    )
    # Above 2^53: no float holds it exactly.
    catalog.register("big", int_, 9007199254740993)
    catalog.register("zs", _list(INT, True, element_optional=True, entry="casts"), [1, None])
    catalog.register("zn", _list(INT, True, element_optional=True, entry="casts"), None)
    catalog.register("ys", _list(INT, True, element_optional=False, entry="casts"), [1, 2])
    catalog.register(
        "xss", _list(INT, False, False, element_optional=False, entry="casts"), [[1, 2], [3]]
    )
    catalog.register(
        "posts",
        _list(
            _struct(title=text, tags=_list(TEXT, False, element_optional=False, entry="casts")),
            False,
            element_optional=False,
            entry="casts",
        ),
        [{"title": "p1", "tags": ["x", "y"]}, {"title": "p2", "tags": ["y"]}],
    )
    c = _single(_struct(c=_single(FLOAT, optional=True)), optional=True)
    b = _single(_struct(b=c), optional=True)
    catalog.register(
        "visits",
        _list(_struct(id=int_, a=b), False, element_optional=False, entry="casts"),
        [
            {"id": 1, "a": {"b": {"c": 1.5}}},
            {"id": 2, "a": None},
            {"id": 3, "a": {"b": None}},
            {"id": 4, "a": {"b": {"c": None}}},
        ],
    )
    return catalog


@dataclass(frozen=True)
class Catalog:
    """A catalog the corpus runs on: its name, and its builder."""

    name: str
    build: Callable[[], SchemaCatalog]


UNIVERSITY = Catalog("university", build_university_catalog)
OPTIONAL = Catalog("optional", build_optional_catalog)
CASTS = Catalog("casts", build_casts_catalog)

CATALOGS: dict[str, Catalog] = {catalog.name: catalog for catalog in (UNIVERSITY, OPTIONAL, CASTS)}
