"""How the builder types optional values (docs/types.md), over a catalog
with nulls."""

import pytest

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter
from nql.planner.parser import Parser
from tests.optional_catalog import build_optional_catalog


@pytest.fixture(scope="module")
def optional_catalog() -> SchemaCatalog:
    return build_optional_catalog()


@pytest.mark.parametrize(
    ("source", "expected"),
    [
        # A field of an optional struct is optional; `T??` is `T?`.
        ("r.f", "int?"),
        ("s.g", "int?"),
        ("s_null.marks", "int @ (A?,)"),
        ("transcripts.marks", "int? @ (A, B?)"),
        # A filter keeps the elements as they are.
        ("marks[true]", "int? @ (A,)"),
        # flatten keeps the elements as they are.
        ("flatten(xs.(marks))", "int? @ (A,)"),
        # A lift repeats values, nulls included.
        ("rows.{a: mark}", "{a: int?} @ (A,)"),
        ("{a: mark}", "{a: int?}"),
    ],
)
def test_built_types_carry_optional_flags(
    source: str, expected: str, optional_catalog: SchemaCatalog
) -> None:
    plan = Builder(optional_catalog).build(Parser().parse(source))
    assert TypeFormatter().format(plan.output_type) == expected


# (query, part of the annotation error)
ANNOTATION_ERRORS: list[tuple[str, str]] = [
    ("xs + marks", "between two lists"),
    ("mark[true]", "non-singleton"),
    ("rows[f > 0]", "not bool?"),
    ("count(marks)", "over optional elements is not supported yet"),
    ("count(zs)", "of an optional list is not supported yet"),
    ("sum(people.age)", "over optional elements is not supported yet"),
    ("count(people.scores)", "over optional elements is not supported yet"),
    ("group(people, by: {name}, into: {s: sum(age)})", "over optional elements"),
    ("group(rows)", "optional elements is not supported yet"),
    ("group(opt_rows)", "optional list or optional elements is not supported yet"),
    ("group(people, by: {age})", "group key 'age' may contain null"),
    ("group(people, by: {a: {b: age}})", "group key 'a' may contain null"),
    ("group(xs.{k: mark}, by: {k})", "group key 'k' may contain null"),
    ("flatten(grid)", "optional inner lists is not supported yet"),
    ("flatten(nested)", "optional inner lists is not supported yet"),
    # Not implemented yet.
    ("r.(f)", "step on an optional value"),
    ("r.{f}", "step on an optional value"),
    ("ys.(it + 1)", "step on an optional value"),
    ("ys[it > 1]", "step on an optional value"),
    ("people.(scores.(it))", "step on an optional value"),
    # A step on a list of optional lists will bind each optional inner list.
    ("people.scores[it > 3]", "list of optional lists"),
    ("nested.(it)", "list of optional lists"),
    ("transcripts.marks.{a: it}", "list of optional lists"),
]


@pytest.mark.parametrize(("source", "message"), ANNOTATION_ERRORS)
def test_optional_annotation_errors(
    source: str, message: str, optional_catalog: SchemaCatalog
) -> None:
    with pytest.raises(AnnotationError, match=message):
        Builder(optional_catalog).build(Parser().parse(source))
