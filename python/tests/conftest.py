import pytest

from nql.planner.parser import Parser


@pytest.fixture(scope="session")
def parser() -> Parser:
    return Parser()
