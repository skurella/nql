"""The sort and prefix spike (docs/directions/2026-12-05-sort-and-prefix.md): each test
checks one claim of the design on the university catalog plus a
`transactions` table, or on the optional catalog."""

import math
from functools import cache

import pytest

from nql.catalog import SchemaCatalog
from nql.errors import AnnotationError, ExecutionError, UnsupportedError
from nql.functions.kernels import sort_key
from nql.planner import lqp
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter, format_lqp
from nql.planner.parser import Parser
from nql.types.cardinality import Alignment, Axis, CatalogEntry
from nql.types.default_catalog import FLOAT, INT, TEXT, TYPE_CATALOG
from nql.types.element import FieldDef, StructType
from nql.types.type import NqlType
from nql.values import Value
from tests.catalogs import build_optional_catalog, build_university_catalog
from tests.type_checked_executor import TypeCheckedExecutor

TRANSACTIONS: list[Value] = [
    {"ts": 3, "account": "A", "amount": -30},
    {"ts": 1, "account": "A", "amount": 100},
    {"ts": 4, "account": "B", "amount": 20},
    {"ts": 2, "account": "B", "amount": 50},
    {"ts": 5, "account": "A", "amount": 20},
]


@cache
def _transactions_catalog() -> SchemaCatalog:
    """A catalog with `transactions` and the university's `courses`."""
    from tests.catalogs import build_university_catalog

    university = build_university_catalog()
    catalog = SchemaCatalog()
    catalog.register("courses", university.get_type("courses"), university.get_value("courses"))
    catalog.register(
        "transactions",
        NqlType(
            StructType(
                fields=(
                    FieldDef("ts", NqlType(INT, optional=False)),
                    FieldDef("account", NqlType(TEXT, optional=False)),
                    FieldDef("amount", NqlType(INT, optional=False)),
                )
            ),
            cardinality=(Axis(Alignment(CatalogEntry("transactions")), optional=False),),
            optional=False,
        ),
        TRANSACTIONS,
    )
    return catalog


def _build(query: str, catalog: SchemaCatalog) -> lqp.LQPNode:
    return Builder(catalog).build(Parser().parse(query))


def _run(query: str, catalog: SchemaCatalog | None = None) -> Value:
    catalog = catalog or _transactions_catalog()
    return TypeCheckedExecutor(catalog).execute(_build(query, catalog))


def _type(query: str, catalog: SchemaCatalog | None = None) -> str:
    return TypeFormatter().format(_build(query, catalog or _transactions_catalog()).output_type)


@pytest.mark.parametrize(
    ("query", "expected"),
    [
        ("sort(transactions, by: {ts}).ts", [1, 2, 3, 4, 5]),
        ("sort(transactions, by: {amount}).ts", [3, 4, 5, 2, 1]),
        # Each `by:` field is a list over the elements; `desc` marks it.
        ("sort(transactions, by: {a: desc(amount)}).ts", [1, 2, 4, 5, 3]),
        ("sort(transactions, by: {a: amount * -1}).ts", [1, 2, 4, 5, 3]),
        ("sort(transactions, by: {account, a: desc(amount)}).ts", [1, 5, 3, 2, 4]),
        ("sort(transactions, by: {a: desc(account), ts}).ts", [2, 4, 1, 3, 5]),
        # Without `by:`, the element is the key, in its list's direction.
        ("sort(transactions.amount)", [-30, 20, 20, 50, 100]),
        ("sort(desc(transactions.amount))", [100, 50, 20, 20, -30]),
        # `by:` may start with a binder, as `group`'s may.
        ("sort(transactions, by: {t => a: desc(t.amount)}).ts", [1, 2, 4, 5, 3]),
        ("sort(asc(desc(transactions.amount)))", [-30, 20, 20, 50, 100]),
        # `by:` fields read from a marked list are new lists, ascending.
        ("sort(desc(transactions), by: {ts}).ts", [1, 2, 3, 4, 5]),
        ("sort(desc(transactions), by: {a: sum([amount])}).ts", [3, 4, 5, 2, 1]),
        ("sort(transactions.(desc(amount)).(max([it, 0])!))", [0, 20, 20, 50, 100]),
        ("sort(transactions, by: {a: desc(amount) + 0}).ts", [3, 4, 5, 2, 1]),
        ("sort(transactions, by: {a: desc(amount + ts)}).ts", [1, 2, 5, 4, 3]),
        ("sort(transactions, by: {account: desc(account), a: asc(amount)}).ts", [4, 2, 3, 5, 1]),
        ("sort(transactions).ts", [1, 2, 3, 4, 5]),
        ("sort(desc(transactions)).ts", [5, 4, 3, 2, 1]),
        ("sort([3, 1, 2])", [1, 2, 3]),
        ("sort(desc([3, 1, 2]))", [3, 2, 1]),
        # Stable: equal keys keep their order.
        ("sort(transactions, by: {account}).ts", [3, 1, 5, 4, 2]),
        ("sort(transactions, by: {x: 1}).ts", [3, 1, 4, 2, 5]),
        ("sort(transactions, by: {x: desc(1)}).ts", [3, 1, 4, 2, 5]),
        # Inside a projection, once per row of K.
        (
            "courses.(sort(lectures, by: {w: desc(week)}).week)",
            [[3, 2, 1], [3, 2, 1], [3, 2, 1]],
        ),
        ("courses.(sort(desc(lectures.week)))", [[3, 2, 1], [3, 2, 1], [3, 2, 1]]),
        (
            "transactions | group(it, by: {account},"
            " into: {ts: sort(it, by: {a: desc(amount)}).ts})",
            [{"account": "A", "ts": [1, 5, 3]}, {"account": "B", "ts": [2, 4]}],
        ),
        (
            "sort(courses, by: {n: count(lectures)}).title",
            ["Signals and Systems", "Information Theory", "VLSI Design"],
        ),
        # A list keeps its direction through a filter and a sort.
        ("sort(desc(transactions.amount)[it > 0])", [100, 50, 20, 20]),
        ("sort(sort(desc(transactions.amount)))", [100, 50, 20, 20, -30]),
    ],
)
def test_sort(query: str, expected: Value) -> None:
    assert _run(query) == expected


def _last_alignment(query: str) -> Alignment:
    return _build(query, _transactions_catalog()).output_type.cardinality[-1].alignment


@pytest.mark.parametrize(
    ("query", "expected"),
    [
        # Elements that are lists move whole (decision 5); `it` is the list.
        ("sort(degrees.years, by: {n: count(it)}).year", [[], [1, 2], [1, 2]]),
        ("sort(degrees.years, by: {n: desc(count(it))}).(count(it))", [2, 2, 0]),
        (
            "sort(degrees.years.modules, by: {n: count(it)}).code",
            [[], [["EE101", "EE102"], ["EE201"]], [["EE103"], []]],
        ),
        ("sort(degrees, by: {n: count(years)}).years.year", [[], [1, 2], [1, 2]]),
        ("degrees.(sort(years, by: {y: desc(year)}).year)", [[2, 1], [2, 1], []]),
        ("sort(flatten(degrees.years), by: {y: desc(year)}).year", [2, 2, 1, 1]),
    ],
)
def test_sort_of_lists(query: str, expected: Value) -> None:
    assert _run(query, build_university_catalog()) == expected


def test_sorted_list_has_a_fresh_alignment() -> None:
    """A sorted list does not zip pointwise with the unsorted one."""
    assert _last_alignment("sort(transactions, by: {amount})") != _last_alignment("transactions")


def test_sort_plan_text() -> None:
    plan = format_lqp(_build("sort(transactions, by: {a: desc(amount)})", _transactions_catalog()))
    assert "desc %" in plan
    assert "sort %" in plan


@pytest.mark.parametrize(
    ("query", "type_text", "value"),
    [
        # `desc` marks the list, not the values.
        ("desc(transactions.amount)", "int @ (A[desc],)", [-30, 100, 20, 50, 20]),
        ("desc(desc(transactions.amount))", "int @ (A[desc],)", [-30, 100, 20, 50, 20]),
        # `asc` sets the direction back to ascending, whatever it was.
        ("asc(transactions.amount)", "int @ (A,)", [-30, 100, 20, 50, 20]),
        ("asc(desc(transactions.amount))", "int @ (A,)", [-30, 100, 20, 50, 20]),
        ("desc(asc(transactions.amount))", "int @ (A[desc],)", [-30, 100, 20, 50, 20]),
        ("courses.(desc(lectures.week))", "int @ (A, B[desc])", [[1, 2, 3], [1, 2, 3], [1, 2, 3]]),
        # What removes or replaces the list drops the mark.
        ("sum(desc(transactions.amount))", "int", 160),
        ("desc(transactions.amount)[it > 0]", "int @ (A[desc],)", [100, 20, 50, 20]),
        # Concatenating lists makes a new list.
        ("flatten(courses.(desc(lectures.week)))", "int @ (A,)", [1, 2, 3, 1, 2, 3, 1, 2, 3]),
        # A value computed from a marked list is a new list, so it is
        # ascending: an operator's result, a field's values, new structs.
        ("desc(transactions.amount).(it * 2)", "int @ (A,)", [-60, 200, 40, 100, 40]),
        ("desc(transactions.amount) * 2", "int @ (A,)", [-60, 200, 40, 100, 40]),
        ("transactions.(desc(amount) + 0)", "int @ (A,)", [-30, 100, 20, 50, 20]),
        ("transactions.(0 + desc(amount))", "int @ (A,)", [-30, 100, 20, 50, 20]),
        ("transactions.(-desc(amount))", "int @ (A,)", [30, -100, -20, -50, -20]),
        ("desc(transactions).amount", "int @ (A,)", [-30, 100, 20, 50, 20]),
        ("desc(transactions).{ts}.ts", "int @ (A,)", [3, 1, 4, 2, 5]),
        # So is anything else built per row of a marked list: an aggregate,
        # a literal, a list.
        ("desc(transactions.amount).(sum([it]))", "int @ (A,)", [-30, 100, 20, 50, 20]),
        ("desc(transactions.amount).(1)", "int @ (A,)", [1, 1, 1, 1, 1]),
        (
            "desc(transactions.amount).([it])",
            "int @ (A, B)",
            [[-30], [100], [20], [50], [20]],
        ),
        # The elements themselves keep it.
        ("desc(transactions.amount).(it)", "int @ (A[desc],)", [-30, 100, 20, 50, 20]),
    ],
)
def test_direction_in_types(query: str, type_text: str, value: Value) -> None:
    assert _type(query) == type_text
    assert _run(query) == value


@pytest.mark.parametrize(
    ("query", "error", "message"),
    [
        ("sort(transactions, by: amount)", AnnotationError, "'by:' must be a struct"),
        ("sort(courses.lectures)", AnnotationError, "sort key is not orderable"),
        ("sort(degrees.years, by: {year})", AnnotationError, "field 'year' is a list"),
        ("sort(transactions, by: it)", AnnotationError, "'by:' must be a struct"),
        ("sort(courses, by: {lectures})", AnnotationError, "field 'lectures' is a list"),
        ("sort(courses)", AnnotationError, "sort key is not orderable: field 'lectures' is a list"),
        ("sort(degrees.years)", AnnotationError, "sort key is not orderable"),
        ("courses.{s: sort(title)}", AnnotationError, "non-singleton"),
        ("sort(transactions, by: {account, desc(amount)})", Exception, "infer the name"),
        # `desc` takes a list of orderable values that are not lists.
        ("desc(1)", AnnotationError, "desc takes a list, but this is one value"),
        ("sort([desc(3), 1, 2])", AnnotationError, "desc takes a list, but this is one value"),
        ("desc(courses.lectures.week)", AnnotationError, "each element here is a list"),
        ("desc(courses)", AnnotationError, "not orderable: field 'lectures' is a list"),
        ("asc(1)", AnnotationError, "asc takes a list, but this is one value"),
        ("asc(courses.lectures.week)", AnnotationError, "each element here is a list"),
    ],
)
def test_sort_errors(query: str, error: type[Exception], message: str) -> None:
    catalog = _transactions_catalog() if "degrees" not in query else build_university_catalog()
    with pytest.raises(error, match=message):
        _build(query, catalog)


@pytest.mark.parametrize(
    ("query", "expected"),
    [
        # Null after every present value; first under desc.
        ("people | sort(it, by: {age}).name", ["Cy", "Ada", "Bo"]),
        ("people | sort(it, by: {a: desc(age)}).name", ["Bo", "Ada", "Cy"]),
        ("people | sort(it, by: {address}).name", ["Ada", "Cy", "Bo"]),
        # Optional elements: a null element's key is null (decision 10).
        ("sort(marks)", [6, 8, None]),
        ("sort(desc(marks))", [None, 8, 6]),
        ("rows | sort(it, by: {f})", [{"f": -1}, {"f": 5}, None]),
        ("rows | sort(it, by: {g: desc(f)})", [None, {"f": 5}, {"f": -1}]),
    ],
)
def test_sort_optional_keys(query: str, expected: Value) -> None:
    assert _run(query, build_optional_catalog()) == expected


def test_assert_present_keeps_the_direction() -> None:
    """`!` gives back the same list, so it keeps the list's direction."""
    catalog = build_optional_catalog()
    assert _type("desc(zs)!", catalog) == "int @ (A[desc],)"
    assert _run("sort(desc(zs)!)", catalog) == [2, 1]


def test_single_keeps_the_direction_of_the_picked_elements_lists() -> None:
    query = 'single((courses.{title, w: desc(lectures.week)})[title = "VLSI Design"]) | sort(it.w)'
    assert _type(query) == "int @ (A[desc],)"
    assert _run(query) == [3, 2, 1]


@pytest.mark.parametrize("query", ["sort(ys)", "sort(zs)", "sort(nested, by: {n: count(it)})"])
def test_sort_of_optional_lists_is_not_supported(query: str) -> None:
    with pytest.raises(UnsupportedError):
        _build(query, build_optional_catalog())


def test_failing_key_fails_the_sort_only_where_needed() -> None:
    with pytest.raises(ExecutionError, match="division by zero"):
        _run("xs | sort(it, by: {k: 10 // (it - 2)})", build_optional_catalog())
    assert _run("{a: sort(transactions, by: {k: 1 // 0}), b: 2}.b") == 2


def test_float_order_puts_nan_after_numbers_and_null_last() -> None:
    key = sort_key(FLOAT, TYPE_CATALOG, descending=False)
    values: list[Value] = [2.0, None, math.nan, -1.0, math.inf]
    ordered = sorted(values, key=key)
    assert ordered[:3] == [-1.0, 2.0, math.inf]
    assert isinstance(ordered[3], float) and math.isnan(ordered[3])
    assert ordered[4] is None
    desc_key = sort_key(FLOAT, TYPE_CATALOG, descending=True)
    assert sorted([1.0, None, 3.0], key=desc_key) == [None, 3.0, 1.0]


RUNNING_TOTALS = (
    "sort(transactions, by: {ts}) | prefix(it, of: amount, into: {running_total: sum(it)})"
)


def test_prefix_running_totals() -> None:
    """The Language page's example."""
    assert _type(RUNNING_TOTALS) == (
        "{ts: int, account: text, amount: int, running_total: int} @ (A,)"
    )
    assert [row["running_total"] for row in _run(RUNNING_TOTALS)] == [  # type: ignore[index, union-attr]
        100,
        150,
        120,
        140,
        160,
    ]


@pytest.mark.parametrize(
    ("query", "expected"),
    [
        # `of:` defaults to the element, `into:` to `{value: it}`.
        (
            "prefix(transactions).(count(value))",
            [1, 2, 3, 4, 5],
        ),
        # `of:` giving a struct: its fields are lists in `into:`, and shadow
        # the element's.
        (
            "transactions | prefix(it, of: {amount, ts}, into: {n: count(it), s: sum(amount)}).s",
            [-30, 70, 90, 140, 160],
        ),
        # The element's fields are in scope in `into:`.
        (
            "transactions | prefix(it, of: amount, into: {d: amount - min(it)}).d",
            [0, 130, 50, 80, 50],
        ),
        # Once per row of K.
        (
            "courses.(prefix(lectures, of: week, into: {s: sum(it)}).s)",
            [[1, 3, 6], [1, 3, 6], [1, 3, 6]],
        ),
    ],
)
def test_prefix(query: str, expected: Value) -> None:
    assert _run(query) == expected


def test_prefix_keeps_the_input_alignment() -> None:
    """One row per element, in order: it zips with its input."""
    assert _last_alignment("prefix(transactions, of: amount)") == _last_alignment("transactions")


@pytest.mark.parametrize(
    ("query", "message"),
    [
        ("prefix(transactions.amount)", "requires a struct"),
        ("prefix(courses.lectures)", "requires a struct|each element here is a list"),
        ("prefix(transactions, into: {ts: 1})", "duplicate field 'ts'"),
        ("prefix(courses, of: lectures)", "must be one value per element"),
    ],
)
def test_prefix_errors(query: str, message: str) -> None:
    with pytest.raises(AnnotationError, match=message):
        _build(query, _transactions_catalog())


@pytest.mark.parametrize(
    "call",
    [
        "sort(transactions.amount)",
        "prefix(transactions, into: {n: count(it)}).n",
        "prefix(transactions, of: ts).(count(value))",
    ],
)
def test_many_defaulted_arguments_in_one_query(call: str) -> None:
    """A default argument the builder visits is kept alive, so a later
    default cannot reuse its `id` (review finding: "AST node built twice")."""
    query = "{" + ", ".join(f"f{i}: {call}" for i in range(300)) + "}"
    assert isinstance(_run(query), dict)
