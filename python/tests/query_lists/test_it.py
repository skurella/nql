from tests.queries import IT_ANNOTATION_ERROR_QUERIES, IT_QUERIES
from tests.query_lists import query_test

test_it = query_test(__name__, IT_QUERIES, IT_ANNOTATION_ERROR_QUERIES)
