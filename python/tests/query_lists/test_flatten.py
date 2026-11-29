from tests.queries import FLATTEN_ANNOTATION_ERROR_QUERIES, FLATTEN_QUERIES
from tests.query_lists import query_test

test_flatten = query_test(__name__, FLATTEN_QUERIES, FLATTEN_ANNOTATION_ERROR_QUERIES)
