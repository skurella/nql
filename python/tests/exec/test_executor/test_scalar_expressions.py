import pytest

from nql.catalog import SchemaCatalog
from nql.errors import ExecutionError
from nql.exec.executor import Executor
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser


@pytest.mark.parametrize(
    ("source", "message"),
    [
        ("7 / 0", "division by zero"),
        ("7.0 / 0", "division by zero"),
        ("7 / 0.0", "division by zero"),
        ("7 % 0", "modulo by zero"),
        ("7.0 % 0", "modulo by zero"),
        ("7 % 0.0", "modulo by zero"),
        ("7 / -0.0", "division by zero"),
        ("students->(cohort / 0)", "division by zero"),
        ("students->(cohort % 0)", "modulo by zero"),
        ("courses->{x: lectures->(week / 0)}", "division by zero"),
        ("7 // 0", "division by zero"),
        (f"{10**400} / 3", "too large for a float"),
        (f"{10**400} * 1.5", "too large for a float"),
        (f"avg(students->(cohort * {10**400}))", "too large for a float"),
        ("students->(cohort // 0)", "division by zero"),
        ("courses->{x: lectures->(week // 0)}", "division by zero"),
    ],
)
def test_by_zero_raises(source: str, message: str, parser: Parser, catalog: SchemaCatalog) -> None:
    node = parser.parse(source)
    plan = Builder(catalog).build(node)
    with pytest.raises(ExecutionError, match=message):
        Executor(catalog).execute(plan)
