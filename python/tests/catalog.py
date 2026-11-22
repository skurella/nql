from dataclasses import dataclass

from nql.catalog import SchemaCatalog
from nql.types import FieldDef, IntType, NqlType, StructType, TextType
from nql.types.cardinality import Alignment, Axis

__test__ = False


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


def build_catalog_alignments() -> CatalogAlignments:
    return CatalogAlignments(
        students=Alignment(),
        staff=Alignment(),
        courses=Alignment(),
        lectures=Alignment(),
        labs=Alignment(),
        results=Alignment(),
        degrees=Alignment(),
        years=Alignment(),
        modules=Alignment(),
    )


def build_test_catalog(alignments: CatalogAlignments) -> SchemaCatalog:
    catalog = SchemaCatalog()

    catalog.register("department", NqlType(TextType()), "Electronic Engineering")
    catalog.register(
        "term",
        NqlType(
            StructType(
                fields=(
                    FieldDef("name", NqlType(TextType())),
                    FieldDef("weeks", NqlType(IntType())),
                )
            )
        ),
        {"name": "Spring 2026", "weeks": 12},
    )
    catalog.register(
        "grading",
        NqlType(
            StructType(
                fields=(
                    FieldDef("pass_mark", NqlType(IntType())),
                    FieldDef("distinction_mark", NqlType(IntType())),
                )
            )
        ),
        {"pass_mark": 50, "distinction_mark": 70},
    )

    catalog.register(
        "students",
        NqlType(
            StructType(
                fields=(
                    FieldDef("name", NqlType(TextType())),
                    FieldDef("cohort", NqlType(IntType())),
                )
            ),
            cardinality=(Axis(alignments.students),),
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
            StructType(
                fields=(
                    FieldDef("name", NqlType(TextType())),
                    FieldDef("title", NqlType(TextType())),
                )
            ),
            cardinality=(Axis(alignments.staff),),
        ),
        [
            {"name": "Nyquist", "title": "Professor"},
            {"name": "Shannon", "title": "Professor"},
            {"name": "Mead", "title": "Lecturer"},
        ],
    )

    lecture_type = NqlType(
        StructType(
            fields=(FieldDef("week", NqlType(IntType())), FieldDef("title", NqlType(TextType())))
        ),
        cardinality=(Axis(alignments.lectures),),
    )
    lab_type = NqlType(
        StructType(
            fields=(FieldDef("week", NqlType(IntType())), FieldDef("room", NqlType(TextType())))
        ),
        cardinality=(Axis(alignments.labs),),
    )
    catalog.register(
        "courses",
        NqlType(
            StructType(
                fields=(
                    FieldDef("title", NqlType(TextType())),
                    FieldDef("staff_name", NqlType(TextType())),
                    FieldDef("lectures", lecture_type),
                    FieldDef("labs", lab_type),
                )
            ),
            cardinality=(Axis(alignments.courses),),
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
            StructType(
                fields=(
                    FieldDef("student_name", NqlType(TextType())),
                    FieldDef("course_title", NqlType(TextType())),
                    FieldDef("grade", NqlType(IntType())),
                )
            ),
            cardinality=(Axis(alignments.results),),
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
        StructType(
            fields=(FieldDef("code", NqlType(TextType())), FieldDef("credits", NqlType(IntType())))
        ),
        cardinality=(Axis(alignments.modules),),
    )
    year_type = NqlType(
        StructType(fields=(FieldDef("year", NqlType(IntType())), FieldDef("modules", module_type))),
        cardinality=(Axis(alignments.years),),
    )
    catalog.register(
        "degrees",
        NqlType(
            StructType(
                fields=(FieldDef("name", NqlType(TextType())), FieldDef("years", year_type))
            ),
            cardinality=(Axis(alignments.degrees),),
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
