"""How the builder types optional values (docs/types.md)."""

import pytest

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError, UnsupportedError
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from tests.conftest import AnnotationChecker, AnnotationErrorChecker
from tests.queries import (
    OPTIONAL_ANNOTATION_ERROR_QUERIES,
    OPTIONAL_QUERIES,
    OPTIONAL_UNSUPPORTED_QUERIES,
)


@pytest.mark.parametrize("source", OPTIONAL_QUERIES)
def test_optional_annotations(
    source: str, optional_catalog: SchemaCatalog, annotation_matches_snapshot: AnnotationChecker
) -> None:
    assert annotation_matches_snapshot(source, optional_catalog)


@pytest.mark.parametrize(
    "source", [*OPTIONAL_ANNOTATION_ERROR_QUERIES, *OPTIONAL_UNSUPPORTED_QUERIES]
)
def test_optional_annotation_errors(
    source: str,
    optional_catalog: SchemaCatalog,
    annotation_error_matches_snapshot: AnnotationErrorChecker,
) -> None:
    assert annotation_error_matches_snapshot(source, optional_catalog)


@pytest.mark.parametrize("source", OPTIONAL_UNSUPPORTED_QUERIES)
def test_unsupported_optional_values_raise_unsupported_error(
    source: str, optional_catalog: SchemaCatalog
) -> None:
    with pytest.raises(UnsupportedError):
        Builder(optional_catalog).build(Parser().parse(source))


@pytest.mark.parametrize("source", OPTIONAL_ANNOTATION_ERROR_QUERIES)
def test_optional_annotation_errors_are_not_unsupported(
    source: str, optional_catalog: SchemaCatalog
) -> None:
    with pytest.raises(AnnotationError) as exc_info:
        Builder(optional_catalog).build(Parser().parse(source))
    assert type(exc_info.value) is AnnotationError
