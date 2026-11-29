from tests.queries import NESTED_CARDINALITY_QUERIES
from tests.query_lists import query_test

test_nested_cardinality = query_test(__name__, NESTED_CARDINALITY_QUERIES)
