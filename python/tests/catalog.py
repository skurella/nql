from dataclasses import dataclass

from nql.catalog import SchemaCatalog
from nql.types import Alignment, FieldDef, IntType, StructType, TextType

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

    catalog.register("department", TextType(), "Electronic Engineering")
    catalog.register(
        "term",
        StructType(fields=(FieldDef("name", TextType()), FieldDef("weeks", IntType()))),
        {"name": "Spring 2026", "weeks": 12},
    )
    catalog.register(
        "grading",
        StructType(
            fields=(
                FieldDef("pass_mark", IntType()),
                FieldDef("distinction_mark", IntType()),
            )
        ),
        {"pass_mark": 50, "distinction_mark": 70},
    )

    catalog.register(
        "students",
        StructType(
            fields=(FieldDef("name", TextType()), FieldDef("cohort", IntType())),
            cardinality=(alignments.students,),
        ),
        [
            {"name": "Ada", "cohort": 2024},
            {"name": "Grace", "cohort": 2023},
            {"name": "Katherine", "cohort": 2024},
        ],
    )

    catalog.register(
        "staff",
        StructType(
            fields=(FieldDef("name", TextType()), FieldDef("title", TextType())),
            cardinality=(alignments.staff,),
        ),
        [
            {"name": "Nyquist", "title": "Professor"},
            {"name": "Shannon", "title": "Professor"},
            {"name": "Mead", "title": "Lecturer"},
        ],
    )

    lecture_type = StructType(
        fields=(FieldDef("week", IntType()), FieldDef("title", TextType())),
        cardinality=(alignments.lectures,),
    )
    lab_type = StructType(
        fields=(FieldDef("week", IntType()), FieldDef("room", TextType())),
        cardinality=(alignments.labs,),
    )
    catalog.register(
        "courses",
        StructType(
            fields=(
                FieldDef("title", TextType()),
                FieldDef("staff_name", TextType()),
                FieldDef("lectures", lecture_type),
                FieldDef("labs", lab_type),
            ),
            cardinality=(alignments.courses,),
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
        StructType(
            fields=(
                FieldDef("student_name", TextType()),
                FieldDef("course_title", TextType()),
                FieldDef("grade", IntType()),
            ),
            cardinality=(alignments.results,),
        ),
        [
            {"student_name": "Ada", "course_title": "Signals and Systems", "grade": 91},
            {"student_name": "Grace", "course_title": "Information Theory", "grade": 88},
            {"student_name": "Katherine", "course_title": "VLSI Design", "grade": 94},
            {"student_name": "Ada", "course_title": "Information Theory", "grade": 89},
        ],
    )

    # Three levels of nesting, for aggregates that collapse more than one
    # axis. Includes a year with no modules and a degree with no years.
    module_type = StructType(
        fields=(FieldDef("code", TextType()), FieldDef("credits", IntType())),
        cardinality=(alignments.modules,),
    )
    year_type = StructType(
        fields=(FieldDef("year", IntType()), FieldDef("modules", module_type)),
        cardinality=(alignments.years,),
    )
    catalog.register(
        "degrees",
        StructType(
            fields=(FieldDef("name", TextType()), FieldDef("years", year_type)),
            cardinality=(alignments.degrees,),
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
