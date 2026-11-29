from tests.queries import PIPE_ANNOTATION_ERROR_QUERIES, PIPE_QUERIES
from tests.query_lists import query_test

test_pipe = query_test(__name__, PIPE_QUERIES, PIPE_ANNOTATION_ERROR_QUERIES)
