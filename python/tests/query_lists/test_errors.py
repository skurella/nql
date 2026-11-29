from tests.queries import ANNOTATION_ERROR_QUERIES, COMMENT_ANNOTATION_ERROR_QUERIES
from tests.query_lists import query_test

test_errors = query_test(__name__, ANNOTATION_ERROR_QUERIES, COMMENT_ANNOTATION_ERROR_QUERIES)
