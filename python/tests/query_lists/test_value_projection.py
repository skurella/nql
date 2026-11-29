from tests.queries import VALUE_PROJECTION_ANNOTATION_ERROR_QUERIES, VALUE_PROJECTION_QUERIES
from tests.query_lists import query_test

test_value_projection = query_test(
    __name__, VALUE_PROJECTION_QUERIES, VALUE_PROJECTION_ANNOTATION_ERROR_QUERIES
)
