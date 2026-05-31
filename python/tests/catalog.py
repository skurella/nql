from nql.catalog import SchemaCatalog
from tests.type_strings import schema_type

__test__ = False


def build_test_catalog() -> SchemaCatalog:
    catalog = SchemaCatalog()

    catalog.register("department", schema_type("text"), "Electronic Engineering")
    catalog.register(
        "term",
        schema_type("struct(name: text, weeks: int)"),
        {"name": "Spring 2026", "weeks": 12},
    )
    catalog.register(
        "grading",
        schema_type("struct(pass_mark: int, distinction_mark: int)"),
        {"pass_mark": 50, "distinction_mark": 70},
    )

    catalog.register(
        "students",
        schema_type("struct(name: text, cohort: int)[]"),
        [
            {"name": "Ada", "cohort": 2024},
            {"name": "Grace", "cohort": 2023},
            {"name": "Katherine", "cohort": 2024},
        ],
    )

    catalog.register(
        "staff",
        schema_type("struct(name: text, title: text)[]"),
        [
            {"name": "Nyquist", "title": "Professor"},
            {"name": "Shannon", "title": "Professor"},
            {"name": "Mead", "title": "Lecturer"},
        ],
    )

    catalog.register(
        "courses",
        schema_type("""
            struct(
                title: text,
                staff_name: text,
                lectures: struct(week: int, title: text)[],
                labs: struct(week: int, room: text)[]
            )[]
        """),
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
        schema_type("struct(student_name: text, course_title: text, grade: int)[]"),
        [
            {"student_name": "Ada", "course_title": "Signals and Systems", "grade": 91},
            {"student_name": "Grace", "course_title": "Information Theory", "grade": 88},
            {"student_name": "Katherine", "course_title": "VLSI Design", "grade": 94},
            {"student_name": "Ada", "course_title": "Information Theory", "grade": 89},
        ],
    )

    return catalog
