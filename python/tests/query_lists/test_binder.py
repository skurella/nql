from tests.queries import BINDER_ANNOTATION_ERROR_QUERIES, BINDER_QUERIES
from tests.query_lists import query_test

test_binder = query_test(__name__, BINDER_QUERIES, BINDER_ANNOTATION_ERROR_QUERIES)
