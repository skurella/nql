"""The test queries: families, each run on its catalog (tests/catalogs.py)
and snapshot-tested in tests/planner/snapshot/test_<name>.py, and equivalence
lists, whose pairs must agree as their kind says. `CORPUS` holds both, in
the order this file defines them."""

from dataclasses import dataclass
from enum import Enum

from tests.catalogs import CASTS, OPTIONAL, UNIVERSITY, Catalog


@dataclass(frozen=True, eq=False)
class Queries:
    """A family: queries and the catalog they run on. Its snapshot test is
    `test_<name>` in tests/planner/snapshot/test_<name>.py. Adds itself to
    `CORPUS` when it is made."""

    name: str
    catalog: Catalog
    queries: list[str]

    def __post_init__(self) -> None:
        register(self)


class EquivalenceKind(Enum):
    """What the two queries of each pair of an equivalence list share."""

    TYPE_PLAN_AND_RESULT = "same type, plan and result"
    TYPE_AND_RESULT = "same type and result"


@dataclass(frozen=True, eq=False)
class Equivalences:
    """Pairs of queries on `catalog` that share what `kind` says. Adds itself
    to `CORPUS` when it is made."""

    name: str
    kind: EquivalenceKind
    catalog: Catalog
    pairs: list[tuple[str, str]]

    def __post_init__(self) -> None:
        register(self)

    @property
    def queries(self) -> list[str]:
        """Each query of the pairs once, in order."""
        return list(dict.fromkeys(query for pair in self.pairs for query in pair))


# Every family and equivalence list, in the order this file defines them.
CORPUS: list[Queries | Equivalences] = []


def register(entry: Queries | Equivalences) -> None:
    """Add `entry` to `CORPUS`. The playground snapshot and the corpus
    exporter key entries by name, so a name is used once."""
    assert all(other.name != entry.name for other in CORPUS), f"name {entry.name!r} used twice"
    CORPUS.append(entry)


VALUE_CONSTRUCTION_QUERIES = Queries(
    "values",
    UNIVERSITY,
    [
        "42",
        "0",
        "3.14",
        "0.5",
        '"hello"',
        "true",
        "false",
        "{}",
        "{x: 1}",
        '{name: "Alice", age: 42}',
        "{outer: {inner: 1}}",
        "{point: {x: 1, y: 2}}",
        "{a: 1, b: a + 1}",
        "{a: 1, b: {c: a + 1}}",
        "{a: 1, b: {c: a}}",
        "department",
        "term",
        # Bare-name shorthand in struct literals: `{name}` desugars to `{name: name}`.
        "{department}",
        "{department, term}",
        "{department, summary: {term}}",
        # A keyless field takes the name its expression implies:
        # `{term.{name}}` is `{term: term.{name}}`.
        "{term.{name, weeks}}",
        "{term.{name}, n: term.name}",
        "{term.{name, weeks}.{weeks}}",
        # Function names are not keywords: outside call position they are
        # ordinary names, and identifiers that merely start with one lex whole.
        "{count: 1}",
        "{sum: 1, x: sum}",
        "{min: 1, max: 2, avg: min + max}",
        "{minimum: 1, y: minimum}",
        "{any: true, all: any}",
        # Identifiers that merely start with a reserved word lex whole too.
        "{nothing: 1, not_a: 2, notes: 3}.{nothing, not_a, notes}",
        # `*` in a struct literal.
        "{*}",
        "{a: 1, *}",
        "courses->{x: {*}}",
        "results->({*})",
        "results | {*}",
        "group(results, by: {k: {*}})",
        "group(results, by: {student_name}, into: {x: {*}})",
    ],
)


SCALAR_EXPRESSION_QUERIES = Queries(
    "scalar_expressions",
    UNIVERSITY,
    [
        "1 + 2",
        "1 + 2.0",
        "10 - 3",
        "2 * 3",
        "2 * 3 + 1",
        "(1 + 2) * 3",
        # `/` always yields a float; `//` floors two ints toward negative infinity.
        "11 / 2",
        "10 / -4.0",
        "7 / 2",
        "7 // 2",
        "-7 // 2",
        "7 // -2",
        "-7 // -2",
        "7 // 2 * 2 + 7 % 2",
        "100 // 5 // 2",
        "results->{grade, q: grade // 10}",
        "-5",
        "-(2 + 3)",
        "{x: 3}.x * 2",
        "term.weeks * 2",
        "grading.pass_mark + grading.distinction_mark",
        "grading.distinction_mark - grading.pass_mark",
        "results->{adjusted: grade + 5}",
        "1 = 1",
        "1 != 2",
        "1 < 2",
        "2 <= 2",
        "3 > 2",
        "1 = 1.0",
        "students->cohort >= 2024",
        "results->grade > 90",
        '"hello" = "world"',
        '"hello" != "world"',
        "true = false",
        "true and false",
        "true or false",
        "not true",
        "not (1 = 1)",
        # Where `not` falls among the other operators.
        "not 1 = 2",
        "not 1 = 1 and false",
        "not true or true",
        "not not true",
        "true = not false",
        "1 + not true",
        "-not true",
        # `not` after a field step.
        "{x: 1}.not",
        "(1 < 2) and (3 > 1)",
        "1 < 2 or 3 > 4",
        # `%` is floored, like `//`: the result takes the divisor's sign.
        "7 % 3",
        "-7 % 3",
        "7 % -3",
        "-7 % -3",
        "7.5 % 2",
        "-7.5 % 2",
        "7 % 2.5",
        # `%` binds like `*`, `/` and `//` (left-associative), looser than unary minus.
        "1 + 7 % 4",
        "7 % 3 % 2",
        "2 * 7 % 4",
        "7 % 4 * 2",
        "7 / 2 % 3",
        "7 // 2 % 3",
        "-(7 % 3)",
        "results->{grade, r: grade % 10}",
        "1 - 2",
        "1.0 + 2",
        "10 / 4.0",
        "10.0 / 4",
        "1 / 1",
        "-1",
        "-1.0",
    ],
)


FILTER_QUERIES = Queries(
    "filter",
    UNIVERSITY,
    [
        "students[cohort >= 2024]",
        "students[cohort >= 2024]->{name}",
        'students[name = "Ada"]->{cohort}',
        "courses->[lectures[week > 1]]",
        "courses->[lectures[week > 1]->{title}]",
        "students[true]",
        'students[cohort >= 2024 and name != "Ada"]',
        "students[not (cohort < 2024)]",
        "students[not cohort = 2024]->name",
        "students[cohort >= 2024]->{name, next_cohort: cohort + 1}",
        'students[cohort >= 2024][name = "Ada"]',
        # A filter after a projection filters what the projection gave.
        "students->{n: name, c: cohort}[c >= 2024]",
        "{filtered: students[cohort >= 2024]}",
        # A field named like a function, followed by a filter.
        "courses->{count: lectures}->[count[week > 1]]",
        "(degrees->{name, count: count(flatten(years->[modules]))})[count > 2]",
        "students[cohort % 2 = 0]->{name}",
        # A filter keeps the name of what it filters.
        "courses->{title, lectures[week > 1]}",
        "courses->{title, lectures[week > 1]->{title}}",
        "{students[cohort >= 2024]}",
        # The predicate is one bool per element: the element is `it`.
        "(students->cohort)[it >= 2024]",
        # After a step that gives a list per element, a filter filters that list.
        "courses->[(lectures->week)[it > 1]]",
    ],
)


GROUP_BY_QUERIES = Queries(
    "group_by",
    UNIVERSITY,
    [
        "group(results, by: {student_name})",
        "group(results, by: {student_name})->{student_name, value}",
        "group(staff, by: {title: title})",
        "group(results, by: {student_name, course_title})",
        "group(students->{cohort}, by: {*})",
        # Without `by:` the key is the whole element: distinct elements, each
        # with its occurrences in `value`.
        "group(students->{cohort})",
        "group(students->{cohort})->{cohort, n: count(value)}",
        "group(staff)",
        "group(results, by: {student_name, *})",
        "group(flatten(courses->[lectures]), by: {week})",
        "group(staff, by: {})",
        "group(results->{count: grade, student_name}, by: {count})",
        "group(results->{count: grade, student_name}, by: {count})->{count, n: count(value)}",
        # `value` rows drop the element fields the key carries; others stay,
        # including an element field named `value`.
        "group(results, by: {student_name})->{v: value->{*}}",
        "group(courses, by: {title})",
        # A key is that element field however a step spells it.
        "group(courses, by: {title: it.(title)})",
        "group(courses, by: {title: title.(it)})",
        "group(courses, by: {title: it.(c => c.title)}, into: {n: count(it)})",
        "group(courses, by: {}, into: {})",
        # An argument is one struct per element, constant fields included.
        "group(courses, by: {a: 42})",
        "courses->{g: group(lectures, by: {a: 42}, into: {b: 1})}",
        "group(students, by: {cohort: it.(it).cohort})",
        "group(students, by: {cohort: it.(x => x).cohort})",
        "group(students, by: {cohort: it.(it).(cohort)})",
        "group(group(results, by: {student_name}), by: {student_name})",
        # Inside a body over `value`, a key name resolves outward to the group row.
        "group(results, by: {student_name})->{student_name, v: value->{student_name, grade}}",
        'group(results, by: {student_name})->{student_name, v: value[student_name = "Ada"]}',
        # `by:` is a projection over the element: keys may be computed, renamed,
        # read from outside the element, or refer to earlier keys. A key that is
        # not an element field drops nothing from `value`.
        "group(results, by: {passed: grade >= 90})",
        "group(results, by: {passed: grade >= 90})->{passed, n: count(value)}",
        "group(staff, by: {t: title})",
        "group(results, by: {g: grade, h: g + 1})",
        # A key named like an element field is that field however it reads it.
        "group(results, by: {grade: it.grade})",
        "group(results, by: {g: grade, grade: g})",
        "group(results, by: {half: grade / 2.0})",
        "group(results, by: {passed: grade >= 90, *})",
        "group(flatten(courses->[lectures]), by: {late: week > 1})",
        "courses->{x: group(lectures, by: {staff_name})}",
        "{k: 1, g: group(staff, by: {k})}",
        "group(courses, by: {n: count(lectures)})",
        "degrees->{x: group(years, by: {n: count(modules)})}",
        # Struct and list keys compare by value, lists in order. A key read from
        # outside the element is the same for every element, so one group.
        "group(courses, by: {lectures})",
        "group(courses)",
        "group(staff, by: {term})",
        "group(results, by: {k: {s: student_name}})",
        "group(courses->{w: lectures->week})->{w, n: count(value)}",
        "students->{x: group(results, by: {name})}",
        # The output's list key can be aggregated, filtered and grouped again.
        "group(courses, by: {lectures})->{n: count(lectures)}",
        "group(courses, by: {lectures})[count(lectures) > 2]",
        "group(group(courses, by: {lectures}), by: {lectures})",
        "courses->{x: group(lectures, by: {l: labs->week})}",
        "group(courses, by: {l: lectures[week > 5]})->{n: count(l), m: count(value)}",
        "group(results, by: {e: {}})",
        "group(courses, by: {k: {l: lectures, t: title}})",
        # Element fields shadow outer names in `by:`; groups nest and compose.
        "courses->{x: group(lectures, by: {title})}",
        "courses->[group(lectures, by: {week})]",
        "courses->{x: group(lectures[week > 1], by: {w: week})}",
        "courses->{x: group(lectures, by: {})}",
        # A table named in `by:` is the whole table, the same for every element.
        "group(results, by: {n: count(results)})",
        "group(results, by: {student_name})->{v: group(value, by: {passed: grade >= 90})}",
        # `group` groups the immediate elements of its input; to group across
        # levels, flatten first: at top level all modules of all years and
        # degrees; inside `degrees->{...}`, each degree's modules. A degree with
        # no years, or a year with no modules, contributes no rows.
        "group(flatten(degrees->[years->[modules]]), by: {credits})->{credits, n: count(value)}",
        "degrees->{name, g: group(flatten(years->[modules]), by: "
        "{credits})->{credits, n: count(value)}}",
        "group(flatten(courses->[lectures->{week, staff_name}]), by: {week})->{week, "
        "s: value->staff_name}",
        # A key reading an enclosing name stays with its row; a whole table read
        # in a row is grouped whole.
        "degrees->{name, g: group(flatten(years->[modules]), by: {d: name, "
        "credits})->{d, credits, n: count(value)}}",
        "courses->{title, g: group(flatten(courses->[lectures]), by: {week})->{week, "
        "n: count(value)}}",
        # `into:` is evaluated once per group: `it` is the group's elements (the
        # `value` list), key fields are kept and in scope, and aggregates fold
        # the group.
        "group(results, by: {student_name}, into: {n: count(it), total: sum(it->grade)})",
        "group(results, by: {student_name}, into: {value: it})",
        "group(results, by: {passed: grade >= 90}, into: {who: it->student_name})",
        "group(results, by: {student_name}, "
        "into: {top: max(it->grade), n: count(it[grade >= 90])})",
        # An element's list field is a list of lists per group: `count` counts
        # the group's elements, and `flatten` reaches the inner ones.
        "group(courses, by: {staff_name}, into: {n: count(lectures), m: count(flatten(lectures))})",
        "group(courses, by: {staff_name}, into: {weeks: sum(flatten(lectures->[week]))})",
        "group(students->{cohort}, into: {n: count(it)})",
        "group(staff, by: {}, into: {n: count(it)})",
        "group(results, by: {student_name}, into: {})",
        "group(results, into: {n: count(it)}, by: {student_name})",
        "group(results, by: {student_name}, into: {n: count(it), m: n + 1, k: student_name})",
        "group(results, by: {student_name}, into: {value: count(it)})",
        "group(students, by: {cohort}, into: {names: it->name})",
        "students | group(it, by: {cohort}, into: {n: count(it)})",
        "group(results, by: {student_name}, into: {n: count(it)})->{student_name, n}",
        "group(results, by: {student_name}, into: {n: count(it)})[n > 1]",
        "group(results, by: {student_name}, into: {n: it | count(it)})",
        "group(results, into: {n: 1})",
        "group(courses, by: {lectures}, into: {n: count(lectures)})",
        "group(courses, by: {staff_name}, into: {a: count(it), b: it->{title, n: a}})",
        # `into:` nests in `into:`, and works inside a filter predicate.
        (
            "group(results, by: {student_name},"
            " into: {a: group(it, by: {p: grade >= 90}, into: {n: count(it), s: student_name})})"
        ),
        "courses[count(group(lectures, by: {w: week + count(labs)}, into: {n: count(it)})) > 2]",
        # Nested steps rebind `it`; the group's list is reached through a sibling.
        (
            "group(results, by: {student_name}, into: {all: it, x: it->{g: grade, d: "
            "grade - avg(all->grade)}})"
        ),
        "group(results, by: {student_name}, into: {who: it->{s: student_name}})",
        # `it` in `into:` is the group's elements whatever binders enclose the
        # group; a binder inside `into:` names its own step's value.
        "courses->{c => weeks: group(lectures, by: {late: week > 1}, into: {n: "
        "count(it), t: c.title})}",
        "courses->[it => group(lectures, by: {late: week > 1}, into: {n: count(it)})]",
        "group(results, by: {student_name}, into: {gs: it->(r => r.grade * 2)})",
        "group(results, by: {student_name}, into: {n: it | xs => count(xs)})",
        # The group's fields are in scope as lists, and `*` expands them: each
        # group as a struct of lists.
        "group(results, by: {student_name}, into: {total: sum(grade)})",
        "group(results, by: {student_name}, into: {*})",
        "group(results, by: {student_name}, into: {n: count(it), *})",
        # `*` skips a field written before it, in `into:` and in `by:`.
        "group(results, by: {student_name}, into: {grade: count(it), *})",
        "group(results, by: {g: grade, *})",
        "courses->{weeks: group(lectures, by: {late: week > 1}, into: {t: title})}",
        # An element field named `value` is a group field like any other, by
        # name and through `*`; the group row's own `value` is not in scope.
        "group(results->{student_name, value: grade}, by: {student_name}, into: {*})",
        "group(results->{student_name, value: grade}, by: {student_name}, into: {v: value})",
        "courses->{title, weeks: group(lectures, by: {late: week > 1}, into: {n: count(it)})}",
        "degrees->{name, by_n: group(years, by: {n: count(modules)}, into: {years: it->year})}",
        # Over a flattened input, `into:` folds each group.
        "group(flatten(courses->[lectures]), by: {week}, into: {n: count(it), titles: it->title})",
        "degrees->{name, g: group(flatten(years->[modules]), by: {big: credits >= "
        "20}, into: {n: count(it)})}",
        # Other names resolve outward: here the outer group's `value`.
        (
            "group(results, by: {student_name})->{y: group(value, by: {p: grade >= 90}, "
            "into: {v: count(value)})}"
        ),
    ],
)


FLATTEN_QUERIES = Queries(
    "flatten",
    UNIVERSITY,
    [
        # `flatten` concatenates every axis of its input past the enclosing
        # context into one list, with a fresh alignment.
        "flatten(courses->[lectures])",
        "flatten(courses->[lectures])[week = 1]->title",
        "flatten(degrees->[years->[modules]])->code",
        "flatten(degrees->[years])->year",
        # Inside a row, each row's input is flattened; a list read whole in the
        # row is flattened whole.
        "degrees->{name, codes: flatten(years->[modules])->code}",
        "degrees->[flatten(years->[modules])->code]",
        "courses->{title, n: count(flatten(courses->[lectures]))}",
        # Lateral unnest: carry the enclosing row's fields into the nested rows,
        # then flatten.
        "flatten(courses->[lectures->{title, staff_name}])",
        "flatten(group(results, by: {course_title})->[value->{course_title, n: count(value), *}])",
        # Fewer levels: flatten part of a path.
        "flatten(degrees->[years])->[modules->code]",
        "group(flatten(courses->[lectures]), by: {week})->{week, n: count(value)}",
        # Empty lists contribute no elements.
        "flatten(degrees[false]->[years->[modules]])",
        "flatten(degrees->[years->[modules[false]]])",
        # Flatten of flatten, and flatten in a filter predicate, a pipe, a `by:`
        # struct and a context two axes deep.
        "flatten(flatten(degrees->[years])->[modules])",
        "degrees[count(flatten(years->[modules])) > 2]->name",
        "degrees->[years->[modules]] | flatten(it)->code",
        "group(degrees, by: {n: count(flatten(years->[modules]))})->{n, d: value->name}",
        "degrees->{y: years->{m: flatten(degrees->[years->[modules]])->code}}",
        # One list level past the enclosing context: nothing to flatten.
        "flatten(students)",
        "courses->{x: flatten(lectures)}",
        "flatten(department)",
        "flatten(courses->[lectures], by: {week})",
        "flatten(courses->[lectures], (degrees->[years]))",
        # The inner flatten leaves one list: nothing left to flatten.
        "flatten(flatten(degrees->[years->[modules]]))",
        "flatten(group(flatten(courses->[lectures]), by: {week}))",
        # `group` groups the immediate elements of its input: over a nested
        # list, flatten first. The hint is given only when flattening would help.
        "group(courses->[lectures], by: {week})",
        "degrees->{g: group(years->[modules], by: {credits})}",
        "group(courses->[lectures->week])",
    ],
)


AGGREGATE_QUERIES = Queries(
    "aggregates",
    UNIVERSITY,
    [
        "count(students)",
        "count(students->cohort)",
        "count(students->name)",
        "count(courses->[lectures])",
        "count(flatten(courses->[lectures]))",
        "sum(students->cohort)",
        "sum(flatten(courses->[lectures->week]))",
        "min(students->cohort)",
        "max(students->cohort)",
        "avg(students->cohort)",
        "avg(students->cohort * 1.0)",
        "courses->{lecture_count: count(lectures)}",
        "courses->{total_weeks: sum(lectures->week)}",
        "courses[count(lectures) > 2]",
        "courses[count(lectures) > 2]->{title}",
        "sum(students->cohort) / count(students)",
        "courses->{avg_week: sum(lectures->week) / count(lectures)}",
        "count(students[false])",
        "sum(students[false]->cohort)",
        # `min`, `max` and `avg` of an empty list give null.
        "min(students[false]->cohort)",
        "max(students[false]->cohort)",
        "avg(students[false]->cohort)",
        "degrees->{name, low: min(flatten(years->[modules->credits]))}",
        "degrees->{name, high: max(flatten(years->[modules->credits]))}",
        "degrees->{name, mean: avg(flatten(years->[modules->credits]))}",
        # An aggregate folds the first axis past its context: over a nested list
        # `count` counts the outer list, and `flatten` aggregates every module.
        "count(degrees->[years->[modules]])",
        "degrees->{year_count: count(years->[modules])}",
        "count(flatten(degrees->[years->[modules]]))",
        "sum(flatten(degrees->[years->[modules->credits]]))",
        "max(flatten(degrees->[years->[modules->credits]]))",
        "avg(flatten(degrees->[years->[modules->credits]]))",
        "{total: sum(flatten(degrees->[years->[modules->credits]]))}",
        "degrees->{name, credits: sum(flatten(years->[modules->credits]))}",
        "degrees->{module_count: count(flatten(years->[modules]))}",
        "degrees->{credits_plus_one: sum(flatten(years->[modules->credits])) + 1}",
        "degrees->[years->{year, credits: sum(modules->credits)}]",
        "degrees[sum(flatten(years->[modules->credits])) > 50]->{name}",
        "degrees[count(flatten(years->[modules])) > 0]->{name}",
        # A table named inside a row is the whole table, so every course sees
        # the same total.
        "courses->{title, n: count(students)}",
        "courses[count(students) > 2]->{title}",
        # ...even inside a chain through it: each lecture sees every course's labs.
        "courses->[lectures->{week, n: count(flatten(courses->[labs]))}]",
        # Without `flatten`, each lecture counts the courses.
        "courses->[lectures->{week, n: count(courses->[labs])}]",
        # Struct literals and projections over a single struct add no rows, so
        # the enclosing row stays the context.
        "courses->{x: {n: count(lectures)}}",
        "courses->{x: {n: count(students)}}",
        "degrees[{y: years}.{n: count(flatten(y->[modules]))}.n > 2]->{name}",
        "{c: courses}.{n: count(c->[lectures])}",
        # Projections over a group and nested filter predicates set their own rows.
        "courses->{g: group(lectures, by: {week})->{week, n: count(value)}}",
        "degrees->{x: count(years[count(modules) > 1])}",
        "degrees[count(years[count(modules) > 0]) > 1]->{name}",
        # ...and inside a projection or filter over itself.
        "students[cohort = max(students->cohort)!]->{name}",
        "students[cohort = max(students->cohort)]->{name}",
        "students[cohort = max(students[true]->cohort)!]->{name}",
        "students[any(students->cohort > 2000)]",
        "courses->{n: count(courses)}",
        "courses[true]->{n: count(flatten(courses->[lectures]))}",
        # A name followed by `(` is a call, whitespace or not, even when a field
        # of that name is in scope; elsewhere the name is an ordinary field.
        "count (students)",
        "courses->{count: count(lectures)}",
        "courses->{count: count(lectures), n: count}",
        "count(students->{count: cohort}->count)",
        "courses->{count: lectures}->{n: count(count)}",
        "{sum: 1}.{total: sum(students->cohort) + sum}",
        # `any` and `all` reduce booleans; on an empty input `any` is false and
        # `all` is true ("MSc Communications" has no years).
        "any(students->cohort >= 2024)",
        "any(students->cohort > 2024)",
        "all(students->cohort >= 2024)",
        "all(students->cohort >= 2023)",
        "any(flatten(degrees->[years->[modules->credits]]) > 20)",
        "degrees->{name, a: any(flatten(years->[modules->credits]) > 15), b: "
        "all(flatten(years->[modules->credits]) > 15)}",
        "degrees[any(flatten(years->[modules->credits]) > 20)]->{name}",
        "degrees[all(flatten(years->[modules->credits]) >= 15)]->{name}",
        "degrees[all(flatten(years->[modules->credits]) > 15)]->{name}",
        "any(students[false]->cohort > 0)",
        "all(students[false]->cohort > 0)",
        # `single` gives the one element of a list, a struct or a list
        # included; any other number of elements is an error, raised only
        # where the result needs it. Looking up the one matching row:
        "courses->{title, staff_title: single(staff[name = staff_name]).title}",
        "group(results, by: {k: single(students[name = student_name]->name)})",
        'courses->(single(staff[title = "Professor"]).name)',
        'courses[single(lectures[week = 1]).title = "CMOS Logic"]->title',
        "degrees[d => count(single(degrees[name = d.name]).years) > 0]->{name}",
        # It acts on the immediate elements: an element that is a list is given
        # whole ("MSc Communications" has no years).
        'single(degrees[name = "MEng Electronic Engineering"]->[years->year])',
        'single(degrees[name = "MSc Communications"]->[years->year])',
        'degrees[name = "MSc Communications"]->(single(years))',
        "degrees[count(years) > 0]->[(single(years[year = 1]->[modules]))->code]",
        "degrees->[(single(years[year = 1]->[modules]))->code]",
        'single(single(degrees[name = "MEng Electronic Engineering"]->[years->year]))',
        'single(single(degrees[name = "MEng Electronic Engineering"]->[years[year = 1]->year]))',
        # A list broadcast into every row is picked with a fresh alignment too.
        'single(courses[title = "VLSI Design"]->{all: courses}).all->title',
        "single([1, 2])",
        "single([[1, 2]])",
        "[single([3]), 4]",
        # Each year has its own number of modules: some rows have one.
        "degrees->[years->(single(modules))]",
        "flatten(degrees->[years->{year, n: count(modules), m: single(modules)}])[n = 1]",
        "degrees->[years[count(modules) = 1]->(single(modules))->code]",
        "degrees->{name, y: single(years)}->name",
        'single(courses[title = "nope"]).{a: 1}',
        # A struct keeps its nested lists, under fresh alignments: they no
        # longer belong to the row they came from. Lists that shared an
        # alignment share the fresh one; deeper lists keep theirs.
        'single(courses[title = "VLSI Design"]).lectures->title',
        'single(courses[title = "VLSI Design"])',
        'count(single(degrees[name = "MEng Electronic Engineering"]).years)',
        'single(degrees[name = "MEng Electronic Engineering"]).years->[modules->code]',
        'courses->{title, y: single(degrees[name = "MEng Electronic Engineering"]).years->year}',
        '{a: single(degrees[name = "MEng Electronic Engineering"]).years->year, b: '
        'single(degrees[name = "MSc Communications"]).years->year}',
        'single(degrees[name = "MEng Electronic Engineering"]->{a: years->year, b: years->year})',
        'single(degrees[name = "MEng Electronic Engineering"]->{info: {y: years}, z: years})',
        'single(degrees[name = "MEng Electronic Engineering"]->{y: single(years[year = 1])})',
        "courses->[(single(courses->[courses]))->title]",
        "courses->(o => single(courses[title = o.title]))->[lectures->title]",
        'sum(single(degrees[name = "MSc Communications"]->[years->year]))',
        'flatten(single(degrees[name = "MEng Electronic Engineering"]->[years])->[modules])->code',
        '{a: single(degrees[name = "nope"]).name, b: 1}.b',
        'single(degrees[name = "nope"])',
        "single(staff)",
        "degrees->(single(years))",
        # In `group`'s `into:` and after a pipe.
        "group(results, by: {student_name}, into: {g: single(grade)})",
        "group(results, by: {grade}, into: {r: single(it)})",
        'degrees[name = "MSc Communications"] | single(it)',
        'degrees[name = "MSc Communications"] | d => single(d).years',
        # Nothing to pick from: one value per row.
        "single(5)",
        "degrees->(single(name))",
        "single(single(students))",
    ],
)


ACCESS_AND_PROJECTION_QUERIES = Queries(
    "access_and_projection",
    UNIVERSITY,
    [
        "{x: 1}.x",
        '{name: "Alice"}.name',
        "{a: {b: 99}}.a.b",
        "term.name",
        "grading.pass_mark",
        "{x: 1, y: 2}.{x}",
        "{x: 1}.{x}",
        "{x: 1}.{x: x}",
        "{x: 2}.{z: x * 3}",
        "{x: 1, y: 2}.{*}",
        "{x: 1}.{*, y: x + 1}",
        "{a: 1}.{b: a, c: b + 2}",
        "{a: 1, b: 2}.{a, b}",
        "{x: 1}.{a: 2, b: a * x}",
        "{x: 1, y: 2}.{a: x + y}.{b: a * 2}",
        "{x: 1}.{}",
        "{x: 1, y: 2}.{x: 99, *}",
        # A shorthand field is `name: name`: a sibling ref shares its access node,
        # `*` skips it, and the input frame shadows the catalog.
        "{x: 1}.{x, y: x + 1}",
        "{x: 1, y: 2}.{y, *}",
        "{students: 1}.{students}",
        # A keyless field is likewise named by its expression, and a later
        # sibling refers to it by that name. Parentheses are transparent.
        "{a: {x: 1, y: 2}}.{a.{x, y}}",
        "{a: {b: 1}}.{a.{b}, c: a.b + 1}",
        "students->{term.{name}}",
        "{a: {x: 1}}.{(a).{x}}",
        # Function names used as field names.
        "{count: 1}.count",
        "{count: 1}.{count}",
        "{count: 1}.{n: count + 1}",
        "{group: 1}.{n: group}",
        "{count: 1}.{count: count}",
        "{counter: 1}.{x: counter}",
        "students->{count: cohort}->{count}",
        "students->{count: cohort, *}",
        "{x: 1, y: x + 1}.y",
        "students",
        "students->name",
        "students->cohort",
        "students->{name, cohort}",
        "students->{student: name}",
        "students->{student: name, cohort_copy: cohort}",
        "students->{next_cohort: cohort + 1}",
        "students->{*}",
        "students->{x: cohort}->{y: x}",
        "students->{}",
        "students->{name}->name",
        "staff->{name, title}",
        "courses->{title, staff_name}",
        "results->{student_name, course_title, grade}",
    ],
)


SCOPE_QUERIES = Queries(
    "scope",
    UNIVERSITY,
    [
        # In `xs->s->t` the step `t` does not see the names of `xs`'s element; in
        # `xs->(s->t)` it does.
        "{x: 1}.({a: x + 1}.{b: x})",
        "courses->[lectures->{week, s: staff_name}]",
        "courses->[lectures->{title}]",
        "{students: students, results: results}",
        "{student_names: students->name}",
        "{a: students, b: students}",
        "students->{department: department}",
        "students->{term_name: term.name}",
        "students->{report: {name: name, department: department}}",
        "courses->{department: department, course: title}",
        "courses->{report: {course: title, term: term.name}}",
        "courses->{all_results: {grades: results->grade}}",
        "courses->{all_results: {grades: results->grade, curved: results->grade + 5}}",
        "courses->{all_results: {rows: results->{student_name, grade}}}",
        # A shorthand projection field is `name: name`, so it walks outward like any
        # other name: past the input frame to a catalog entry.
        "students->{name, department}",
        "students->{name, term}",
        "courses->{title, students}",
        # ...or to a sibling of an enclosing struct literal.
        "{a: 1, b: {x: 2}.{x, a}}",
        # ...or to an enclosing projection's input.
        "{x: 1}.{y: {w: 2}.{w, x}}",
        # Sibling reference from inside a nested projection over an unrelated source.
        "courses->{t: title, x: students->{n: t}}",
        # Outer names denote whole values: a name is paired with the rows of the
        # context of the frame it resolves in, and is the whole value over the
        # rest. A table named inside a projection over itself is the whole table.
        "courses->{current: it, nested: courses}",
        "students->{current: it, nested: students}->{d: nested->cohort - current.cohort}",
        "count(courses)",
        "courses->{x: students->{n: count(courses)}}",
        "courses->{n: count(flatten(courses->[lectures]))}",
        "courses->{n: count(courses->[lectures])}",
        "students->{share: cohort / sum(students->cohort)}",
        'courses->{x: courses[title = "VLSI Design"]}',
        "courses->[lectures->{week, c: courses->title}]",
        # A field of an outer current element is that element's field at any depth.
        "students->{name, x: results->{n: name}}",
        "courses->{x: students->{n: count(lectures)}}",
        "students->{name, n: count(results[student_name = name])}",
        "students->{n: name, m: students[name = n]}",
        "courses->{x: term.{n: name, t: title}}",
        "courses->{x: term.(name)}",
        "courses->{t: title, x: lectures->{week, c: t}}",
        "courses->{x: lectures->{y: staff_name = students->name}}",
        # A nested list of an enclosing element, read inside a projection over
        # it, is the whole list; so is a field bound further out.
        "courses->{x: lectures->{n: count(lectures)}}",
        "courses->{p: lectures->week, q: lectures->[week + p]}",
        "courses->{c: it, x: lectures->{y: c}}->[x->y->[lectures->week]]",
        # An operator between two lists applies inside one of them.
        "students->(cohort + cohort)",
        "courses->{q: lectures->(week + week)}",
        "{x: 1}.{a: 1, b: a}",
        "{a: 1, b: {c: a}}",
    ],
)


NESTED_CARDINALITY_QUERIES = Queries(
    "nested_cardinality",
    UNIVERSITY,
    [
        # An error raises only where the result needs it, at every depth.
        "degrees->[years->[modules[false]->(credits + year // 0)]]",
        "courses->[lectures[week > count(labs) // 0]]",
        "degrees->(count(flatten(years->[modules->(credits // 0)])))",
        # A `group` key with an error makes the groups that error: here each
        # course's `g` fails, and only a query that reads `g` raises.
        "courses->{title, g: group(lectures->{w: week // 0}, by: {w})}->title",
        "courses->{title, g: group(lectures->{w: week // 0}, by: {w})}",
        "courses->(count(group(lectures, by: {k: week // 0})))",
        "courses->[lectures->title]",
        "courses->{lectures}",
        "courses->[lectures->{week, course_titles: courses->title}]",
        "courses->[lectures->{week, lab_rooms: courses->[labs->room]}]",
        "courses->[lectures->{meta: {week: week, course_title: title}}]",
        # Names resolved through an enclosing projection's input frame (or an
        # enclosing sibling), lifted to the inner cardinality.
        "courses->{x: labs->{t: title}}",
        "courses->{t: title, x: labs->{n: t}}",
        "courses->{x: labs->{n: count(lectures)}}",
        "courses->{x: lectures[count(labs) > 1]}",
        "courses->{x: lectures[week > count(labs)]->{title}}",
        "courses->{x: labs->{y: lectures->{c: staff_name}}}",
        "courses->{x: labs->{t: {a: staff_name, b: room}}}",
        "courses->{m: {t: title}, x: labs->{n: m}}",
        'courses->{x: labs->{t: staff_name = "Mead" and week > 1}}',
        'courses->{s: staff_name, x: labs[s = "Mead" or week > 1]}',
        # Shorthand fields (`{x}` is `{x: x}`) resolving to an enclosing input or sibling.
        "courses->{x: lectures->{staff_name}}",
        "courses->{t: title, x: labs->{t, room}}",
        # Keyless fields through nested tables.
        "courses->{title, lectures->{week}}",
        "degrees->{name, years->{modules->{credits}}}",
        # A `->` step acts on the immediate elements of what it follows, so after
        # `degrees->[years]` on each degree's list of years, an empty one included.
        "(degrees->[years])->[year]",
        "(degrees->[years])->{year}",
        "(degrees->[years])->{*}",
        "(degrees->[years])->{n: count(it)}",
        "(degrees->[years])->(count(it))",
        "(degrees->[years])->[it[year > 1]]",
        "(degrees->[years])[count(it) > 1]",
        "(degrees->[years])[count(it) > 1]->(count(it))",
        "(degrees->[years])[count(it) > 0][count(it) > 1]",
        "(degrees->[years->[modules]])[count(it) > 1]",
        "(degrees->[years->[modules]])->(count(it))",
        # So does a pipe's bound name, and a field holding a list of lists.
        "degrees->[years] | it->{n: count(it)}",
        "{y: degrees->[years]}.y->(count(it))",
        # After a field that adds an axis, the next step goes one axis deeper:
        # here it acts on each year's list of modules.
        "(degrees->[years])->[modules->{n: count(it)}]",
        # A path inside a row starts one axis past the row's.
        "degrees->{y: (years->[modules])->(count(it))}",
    ],
)


IT_QUERIES = Queries(
    "it",
    UNIVERSITY,
    [
        # A projection over a table: `it` is the current row.
        "students->{name, s: it}",
        "students->{n: it.name}",
        "students->{*, me: it}",
        # ...over a single struct or scalar: the whole input.
        "{x: 1}.{y: it}",
        "term.{t: it, w: it.weeks}",
        "(42).{x: it, y: it + 1}",
        # ...over a scalar list: the element; it contributes no field names.
        "students->cohort->{year: it, next: it + 1}",
        "students->cohort->{}",
        "courses->{x: title.{t: staff_name, u: it}}",
        # A filter: the element being tested.
        "students[it.cohort >= 2024]",
        "(students->cohort)[it >= 2024]",
        "(students->cohort)[it >= 2024][it > 0]->{c: it}",
        "students[it.cohort >= 2024]->{s: it}",
        "(students->{b: cohort > 2023}->b)[it]",
        "courses->[(lectures->week)[it > 1]]",
        "courses->{x: (lectures->week)[it > 1]}",
        "courses->{x: lectures[week > 1]->{w: it}}",
        # Over a group result: the group row.
        "group(students, by: {cohort})->{g: it, n: count(it.value)}",
        # A `by:` struct is a projection's struct over the grouped element.
        "group(students, by: {c: it.cohort})",
        # `it` passed whole to an aggregate.
        "courses->{n: count(it.lectures)}",
        # The innermost binding wins; an outer `it` is reached
        # through a sibling.
        "courses->{c: it.title, x: lectures->{w: it.week}}",
        "courses->{c: it, x: lectures->{w: week, t: c.title}}",
        "students->{a: it}->{b: it}",
        "courses->{x: lectures[it.week > 1]}",
        "degrees[count(years[count(it.modules) > 0]) > 1]->{name}",
        # `it` in a struct literal, and a binder that names the outer value.
        "{a: it}",
        "{a: students->{s: it}, b: it}",
        "{a: students->(it), b: it}",
        "students->{st => r: {s: st, n: st.name}}",
        # Identifiers that merely start with `it` are ordinary names.
        "{item: 1, its: 2}.{item, its}",
        # `it` with nothing around it.
        "it",
        # `it` in a struct literal inside a projection or a pipe.
        "students->{r: {s: it, n: it.name}}",
        "students | {a: it->name}",
        "results | {n: count(it), top: max(it->grade)}",
        "term | {a: it.name, w: it.weeks, d: it.weeks * 2}",
        "courses->{x: lectures | {a: count(it)}}",
        "courses->{x: {it => t: it.title}}",
        "{g => a: (g | it).x}",
        # No field can be named `it`.
        "students->it",
        # A non-struct element has no fields: `*` cannot expand it, and its
        # would-be field names are not in scope.
        "students->cohort->{*}",
        "(42).{*}",
        "students->cohort->{c: cohort}",
        # A filter still needs a list.
        "(42)[it > 1]",
        # Inside a step there is no list to filter; after it, a filter is on the
        # list of the results.
        "students->(cohort[it > 2023])",
        "students->cohort[it > 2023]",
        "students->(cohort)[it > 2023]",
        "students->{n: name, c: cohort}[c >= 2024]",
        "courses->[lectures->(week[it > 1])]",
        "students->cohort[it >= 2024][it > 0]",
    ],
)


PIPE_QUERIES = Queries(
    "pipe",
    UNIVERSITY,
    [
        # `it` is the piped value as a whole, all list levels included.
        "students | count(it)",
        "courses->[lectures] | count(it)",
        "students | group(it, by: {cohort})",
        "students | group(it)",
        "students | s => {a: s->name}",
        # A chain of pipes associates to the left.
        "students | group(it, by: {cohort}) | count(it)",
        # An anonymous let.
        "term | t => {a: t.name, w: t.weeks, d: t.weeks * 2}",
        # A scalar on the left.
        "42 | it + 1",
        "term.weeks | it * 2",
        # A pipe as a postfix input.
        "(students | it)->{name}",
        # Inside a projection field, a filter predicate, a call argument and a
        # `by:` field. The pipe adds no rows, so the aggregate context is the
        # enclosing one.
        "courses->{n: lectures | count(it)}",
        "degrees[years | count(it) > 0]",
        "count(students | it)",
        "count(courses | it->[lectures->week])",
        "sum(flatten(courses | it->[lectures->week]))",
        "group(students, by: {c: cohort | it})",
        # The pipe opens no fields, so names resolve as without it: through an
        # enclosing input frame...
        "courses->{x: lectures | title}",
        "courses->{n: lectures | count(it) + count(labs)}",
        # ...or to an enclosing sibling. The input need not be used.
        "{a: 1, b: 2 | a}",
        # A struct literal on either side stands in the pipe's own position.
        "courses->{x: lectures | ls => {a: count(ls)}}",
        "courses->{x: {a: title} | it}",
        # ...so it differs from the same literal as a projection input, which
        # is not in a row position.
        "courses->{x: {a: title} | it.{b: a}}",
        # An inner pipe rebinds `it` for its body only.
        "1 | (2 | it) + it",
        # The loosest operator: the body is the whole `or`.
        "students | count(it) > 1 or false",
        # The input is evaluated only when the body reads `it`.
        "1 / 0 | 2",
        # The innermost binding wins: a projection or filter inside a pipe body
        # rebinds `it`, and a pipe inside a projection or filter rebinds it for
        # its body; the outer value is reached through a sibling.
        "students | it->{s: it, n: name}",
        "students[it | it.cohort > 2023]",
        "courses->{c: it, n: lectures | count(it), t: c.title}",
        "students->{x: it | it.name}",
        # The left side sees only the enclosing scope.
        "it | 1",
        # A pipe opens no fields.
        "students->{a: name} | a",
        "term | weeks",
        "students | count(name)",
        "{a: 1} | a + 1",
        # `it` is the whole list, so this is an operator between two lists.
        "students->cohort | it + it",
    ],
)


# Piped queries and their prefix forms: each pair has the same type, LQP
# and result. Each pipe body uses `it` once; a second use would share the
# input's LQP where the prefix form builds it twice.
PIPE_EQUIVALENCES = Equivalences(
    "pipe_equivalences",
    EquivalenceKind.TYPE_PLAN_AND_RESULT,
    UNIVERSITY,
    [
        ("students | group(it, by: {cohort}) | count(it)", "count(group(students, by: {cohort}))"),
        ("count(students | it)", "count(students)"),
        ("group(students, by: {c: cohort | it})", "group(students, by: {c: cohort})"),
        ("courses->{x: lectures | title}", "courses->{x: title}"),
        ("students[it | it.cohort > 2023]", "students[it.cohort > 2023]"),
        ("students->{x: it | it.name}", "students->{x: it.name}"),
        ("(students | it)->{name}", "students->{name}"),
        ("courses->{x: {a: title} | it}", "courses->{x: {a: title}}"),
        ("courses->{x: lectures | ls => {a: count(ls)}}", "courses->{x: {a: count(lectures)}}"),
        (
            "courses->{n: lectures | count(it) + count(labs)}",
            "courses->{n: count(lectures) + count(labs)}",
        ),
        ("courses->{x: lectures | it[week > 1]}", "courses->{x: lectures[week > 1]}"),
        (
            "courses->{x: lectures | group(it, by: {week})}",
            "courses->{x: group(lectures, by: {week})}",
        ),
        ("students | count(it) > 1 or false", "count(students) > 1 or false"),
        ("students | count(it)", "count(students)"),
        ("courses->[lectures] | count(it)", "count(courses->[lectures])"),
        ("courses->{n: lectures | count(it)}", "courses->{n: count(lectures)}"),
        ("students | group(it, by: {cohort})", "group(students, by: {cohort})"),
        ("students | group(it)", "group(students)"),
        ("degrees[years | count(it) > 0]", "degrees[count(years) > 0]"),
        ("42 | it + 1", "42 + 1"),
        ("term.weeks | it * 2", "term.weeks * 2"),
        ("students | it->{s: it, n: name}", "students->{s: it, n: name}"),
        ("count(courses | it->[lectures->week])", "count(courses->[lectures->week])"),
    ],
)


# Pairs with the same type and result whose LQPs differ: the piped form
# reads the input once and shares it.
PIPE_RESULT_EQUIVALENCES = Equivalences(
    "pipe_result_equivalences",
    EquivalenceKind.TYPE_AND_RESULT,
    UNIVERSITY,
    [
        (
            "term | t => {a: t.name, w: t.weeks, d: t.weeks * 2}",
            "{a: term.name, w: term.weeks, d: term.weeks * 2}",
        ),
    ],
)


# `into:` queries and their projection forms over the group: each pair has
# the same type and result. The LQPs differ: `group` puts the keys before
# `into:`'s fields with a projection of its own.
GROUP_INTO_EQUIVALENCES = Equivalences(
    "group_into_projection_equivalences",
    EquivalenceKind.TYPE_AND_RESULT,
    UNIVERSITY,
    [
        (
            "group(results, by: {student_name}, into: {n: count(it), total: sum(it->grade)})",
            "group(results, by: {student_name})->{student_name, n: count(value), total: "
            "sum(value->grade)}",
        ),
        (
            "group(results, by: {passed: grade >= 90}, into: {who: it->student_name})",
            "group(results, by: {passed: grade >= 90})->{passed, who: value->student_name}",
        ),
        (
            "group(students->{cohort}, into: {n: count(it)})",
            "group(students->{cohort})->{cohort, n: count(value)}",
        ),
        ("group(staff, by: {}, into: {n: count(it)})", "group(staff, by: {})->{n: count(value)}"),
        (
            "group(results, by: {student_name}, into: {})",
            "group(results, by: {student_name})->{student_name}",
        ),
        (
            "group(results, by: {student_name}, into: {who: it->{s: student_name}})",
            "group(results, by: {student_name})->{student_name, who: value->{s: student_name}}",
        ),
        (
            "courses->{weeks: group(lectures, by: {late: week > 1}, into: {t: title})}",
            "courses->{weeks: group(lectures, by: {late: week > 1})->{late, t: value->title}}",
        ),
        (
            "group(results, by: {student_name}, into: {g => x: g->{d: grade - avg(g->grade)}})",
            "group(results, by: {student_name})->{student_name, x: value->{d: grade - "
            "avg(value->grade)}}",
        ),
    ],
)


# Writing the default `into:` gives the same type and result as leaving it
# out; the LQPs differ by the `into:` projections.
GROUP_INTO_RESULT_EQUIVALENCES = Equivalences(
    "group_into_default_equivalences",
    EquivalenceKind.TYPE_AND_RESULT,
    UNIVERSITY,
    [
        (
            "group(results, by: {student_name}, into: {value: it})",
            "group(results, by: {student_name})",
        ),
        ("group(staff, into: {value: it})", "group(staff)"),
        (
            "courses->{x: group(lectures, by: {late: week > 1}, into: {value: it})}",
            "courses->{x: group(lectures, by: {late: week > 1})}",
        ),
    ],
)


VALUE_PROJECTION_QUERIES = Queries(
    "value_projection",
    UNIVERSITY,
    [
        # `xs->(e)` is `e` per element of `xs`, and `x.(e)` is `e` for `x`: over a
        # table, a single struct, a scalar list, a nested path.
        "students->(name)",
        "students->(cohort + 1)",
        "term.(weeks * 2)",
        "{x: 1}.(x)",
        "{count: 2, price: 3}.(count * price)",
        "students->cohort->(it * 2)",
        "courses->[lectures->(week)]",
        "(42).(it + 1)",
        # `it` is the element; the innermost value projection wins.
        "students->(it)",
        "students->(it.name)",
        "courses->[lectures->(it.week)]",
        # An aggregate's context is the input's rows; a single struct adds none.
        "courses->(count(lectures))",
        "degrees->(sum(flatten(years->[modules->credits])))",
        "degrees->[years->(count(modules))]",
        "term.(count(students))",
        "count(courses->[lectures])",
        "sum(courses->(count(lectures)))",
        "group(students, by: {cohort})->(count(value))",
        # A nested list stays nested.
        "courses->[lectures]",
        "courses->[lectures->week]",
        "degrees->[years->[modules->(credits)]]",
        # A row-independent value is repeated per row.
        "students->(1)",
        "students->(department)",
        "courses->(count(students))",
        "courses->[students->name]",
        "term.(1)",
        "students[cohort > 9999]->(1)",
        # A value projection's body may be a struct literal: one struct per row.
        "courses->({t: title, n: count(lectures)})",
        # Nested inside a projection field or a filter predicate; outer names
        # resolve through the surrounding scopes.
        "courses->{title, w: lectures->(week * 2)}",
        "courses->{x: lectures->[labs]}",
        "courses->{t: title, x: lectures->(t)}",
        "courses->{a: lectures->(week), b: sum(a)}",
        'courses[any(labs->(room = "CAD Lab"))]->{title}',
        # Followed by a field access, a projection, a filter or another value projection.
        "courses->({t: title})->t",
        "students->(it)->{name}",
        "(students->(cohort))[it > 2023]",
        "students->(cohort)->(it + 1)",
        # An operator between two lists is applied inside one of them.
        "students->(cohort + cohort)",
        "courses->{q: lectures->(week + week)}",
        "sum(flatten(courses->[lectures->(week * week)]))",
        "degrees->{x: years->[modules->credits + year]}",
        "group(results, by: {student_name})->{d: value->(grade - grade)}",
        # With a pipe, the innermost binding of `it` wins either way.
        "students | it->(name)",
        "students->(it | it.name)",
        "courses->(lectures | count(it))",
        # A struct's list fields are still two lists inside a value projection.
        "{a: students->cohort, b: students->cohort}.(a + b)",
        "students->(nope)",
        "students->(it.nope)",
        # Names and `it` do not leak out of a value projection.
        "{x: 1}.(x + 1).(x)",
        "term.(nope)",
        # Nothing to fold: `it` is at the value projection's own rows.
        "students->(count(it))",
    ],
)


BINDER_QUERIES = Queries(
    "binder",
    UNIVERSITY,
    [
        # `name =>` names the element of a `.( )` body or a bracket's
        # expression, or a pipe's left side, in place of `it`; the element's
        # fields stay open.
        "courses->(c => count(c.lectures))",
        "courses->(c => count(lectures))",
        "results[r => r.grade > 90]",
        "results[r => grade > 90]->student_name",
        "courses->[lectures[l => l.week > 1]->title]",
        "courses->[lectures->(l => l.week * 2)]",
        "results | rs => count(rs)",
        # `it =>` is the same as no binder.
        "courses->(it => count(it.lectures))",
        "results[it => it.grade > 90]",
        "results | it => count(it)",
        "courses->[it => lectures->{w: it.week}]",
        # Within its own frame the bound name comes before the element's fields.
        "courses->(title => title.staff_name)",
        # An enclosing element's fields still resolve by name.
        "courses->[c => lectures->{title, staff_name}]",
        # A nested step reaches an enclosing element by its bound name.
        "courses->[c => lectures->{title, staff_name: c.staff_name}]",
        "courses->[c => lectures->{w: it.week, t: c.title}]",
        "courses->[c => lectures->[l => labs->"
        "(b => {course: c.title, week: l.week, room: b.room})]]",
        "courses->[lectures | ls => labs->(count(ls))]",
        "courses->[c => group(lectures, by: {week})->{week, t: c.title}]",
        "students->(s => {name, best: results[r => r.student_name = s.name]->grade})",
        "results->(r => {row: r, rank: count(results[o => o.grade > r.grade]) + 1})",
        "courses | cs => students->(count(cs))",
        "courses->(c => lectures | ls => c.title)",
        # Lookup is innermost first: an inner binder, a field of the inner
        # element or a sibling hides an outer bound name, which in turn hides
        # its element's field of the same name.
        "courses->[c => lectures->(c => c.week)]",
        "courses->[title => lectures->{t: title}]",
        "courses->(c => {c: 1, d: c})",
        "courses->[staff_name => lectures->{t: staff_name}]",
        "courses->[c => group(lectures, by: {week})->{week, n: count(value)}]",
        # An inner step without a binder binds `it` again.
        "courses->[c => lectures->{w: it.week}]",
        "courses->[c => lectures[it.week > 1]->title]",
        # A pipe binder names one stage: its body ends at the next `|`, and the
        # name can then be bound again.
        "results | rs => count(rs) | n => n + 1",
        "courses | cs => count(cs) | cs => cs + 1",
        "courses->(lectures | ls => count(ls))",
        "results[r => grade > 90][r => r.grade > 93]",
        # A binder inside the braces of a projection; `*` still expands the
        # element.
        "courses->{c => *, n: count(c.lectures)}",
        "courses->{it => *, n: count(it.lectures)}",
        "courses->{c => x: lectures->{t: c.title}}",
        # `*` expands the element's fields, a field named like the binder too.
        "courses->{title => *, n: count(lectures)}",
        "courses->{c => title, n: count(c.lectures), l: c.lectures->{week}}",
        # A function argument's binder names what the function applies it to:
        # `by:` the element, `into:` the group's elements. Their fields stay open.
        "group(results, by: {student_name}, into: {g => n: count(g)})",
        "group(results, by: {student_name}, into: {g => x: g->{d: grade - avg(g->grade)}})",
        "group(results, by: {student_name}, into: {g => top: g[grade = "
        "max(g->grade)!]->course_title})",
        "group(results, by: {student_name}, into: {g => *})",
        "group(results, by: {student_name}, into: {g => g})",
        "group(results, by: {student_name}, into: {g => n: count(g), grade})",
        "group(results, by: {student_name}, into: {grade => n: count(grade)})",
        "group(results, by: {student_name}, into: {student_name => n: count(student_name)})",
        "group(results, by: {g: grade}, into: {g => n: count(g)})",
        "group(results, by: {student_name}, into: {g =>})",
        "group(results, by: {student_name}, into: {it => n: count(it)})",
        "group(results, by: {r => k: r.grade})",
        "group(results, by: {r => grade: r.grade})",
        "group(results, by: {r => r})",
        "group(results, by: {r => *})",
        "group(results, by: {r => k: r.grade}, into: {r => n: count(r)})",
        "courses->[c => group(lectures, by: {week}, into: {g => t: c.title, n: count(g)})]",
        # A binder on a struct literal, and `*` in it.
        "{g => x: g}",
        "{g => }",
        "courses->{x: {g => a: g, t: title}}",
        "results | {g => n: count(results), e: g}",
        "{it => a: 1}",
        "courses->{x: {it => e: it}}",
        "courses->(lectures | ls => {c: it, n: count(ls)})",
        "group(results, by: {student_name}, into: {x: {g => e: g, n: count(grade)}})",
        "courses->lectures->{x: {g => e: g, w: week}}",
        "courses->(c => {g => e: g, t: c.title})",
        "{g => *, a: g}",
        "{g => *, *}",
        # A binder on a struct literal, read from a deeper step, in empty
        # context rows, and nested.
        "courses->{x: {g => l: lectures->{e: g, week}}}",
        "courses[false]->{x: {g => a: g}}",
        "courses[false]->{g => x: {a: g.title}}",
        "courses->{x: {g => y: {h => a: g, b: h}}}",
        "courses->{c => w: group(lectures, by: {l => k: l.week}, into: {g => n: "
        "count(g), t: c.title})}",
        # A field or an inner binder hides a binder's name.
        "{g => g: 1, h: g}",
        "courses->{g => g: 1, h: g}",
        "courses->{c => x: {c => a: c}}",
        # `it` written directly in a named binder's body names nothing.
        "courses->(c => it.title)",
        "courses->(c => lectures[l => it.week > 1])",
        "courses->lectures[l => it.week > 1]",
        "results[r => it.grade > 90]",
        "courses->{x: lectures->(l => it.week)}",
        "courses->{c => t: it.title}",
        # Names bound inside a body do not leak out of it.
        "courses->(c => title)->(c)",
        "(results | rs => count(rs)) + count(rs)",
        "results | rs => count(rs) | n => n + count(rs)",
        # `it` in a function argument under a binder.
        "group(results, by: {student_name}, into: {g => n: count(it)})",
        "group(results, by: {r => k: it.grade})",
        # `it` under a binder on a struct literal.
        "{g => a: it}",
        "results | {g => n: count(it)}",
        "courses->{x: {g => t: it.title}}",
        'courses[c => {g => a: it.title}.a = "x"]',
        "group(results, by: {student_name}, into: {x: {h => n: count(it)}})",
        # `it` in a struct literal under an outer binder.
        "group(results, by: {student_name}, into: {g => x: {n: count(it)}})",
        # A binder's name does not leak out of its struct.
        "group(results, by: {student_name}, into: {g => n: count(g)})->{x: g}",
        "{g => a: 1}.{b: g}",
        "courses->{g => a: 1}->{b: g}",
        # Duplicates under binders.
        "{g => a: 1, a: 2}",
        "courses->{g => a: 1, a: 2}",
        "group(results, by: {student_name}, into: {g => *, grade: 1})",
    ],
)


# A binder gives the same type, plan and result as `it` in its place.
BINDER_EQUIVALENCES = Equivalences(
    "binder_equivalences",
    EquivalenceKind.TYPE_PLAN_AND_RESULT,
    UNIVERSITY,
    [
        (
            "group(results, by: {student_name}, into: {g => n: count(g)})",
            "group(results, by: {student_name}, into: {n: count(it)})",
        ),
        (
            "group(results, by: {student_name}, into: {g => n: count(g), m: max(g->grade)})",
            "group(results, by: {student_name}, into: {n: count(it), m: max(it->grade)})",
        ),
        ("group(results, by: {r => k: r.grade})", "group(results, by: {k: it.grade})"),
        ("courses->{c => x: c.title}", "courses->{x: it.title}"),
    ],
)


# Optional values (`T?`, docs/language/optional-values.md).
OPTIONAL_QUERIES = Queries(
    "optional",
    OPTIONAL,
    [
        # Scalar operators carry null, per element.
        "mark + 1",
        "five + 1",
        "price * 2",
        "five > 0",
        "flag = flag",
        # `and` and `or` follow three-valued logic.
        "false and flag",
        "flag and false",
        "true or flag",
        "flag or true",
        "true and flag",
        "false or flag",
        "flag or xs->(it > 1)",
        "not flag",
        "-mark",
        "marks + 1",
        "-marks",
        "empty_zs + 1",
        "xs->[zs]",
        "mark + xs",
        "five + xs",
        "ys + 1",
        "zs + 1",
        "mark + zs",
        "xs->(mark)",
        # Field access on a list reads each element's field, null where the
        # element is null.
        "rows->f",
        "transcripts->[marks]",
        "people->[scores]",
        # On a list that is not optional, projections and filters bind each
        # element as it is.
        "rows->(f)",
        "rows->(1)",
        "rows[true]",
        "rows->{*}",
        "people->{name, n: age + 1}",
        # group and flatten over values that are not optional, with optional
        # fields elsewhere.
        "group(people, by: {name}, into: {n: count(it)})->n",
        "flatten(xs[it < 3]->[marks])",
        # count counts null elements and null inner lists.
        "count(marks)",
        "count(people->[scores])",
        "xs->(count(marks))",
        # flatten skips a null inner list.
        "flatten(nested)",
        "flatten(deep)",
        "flatten(transcripts->[marks])",
        "xs->[flatten(nested)]",
        # For each `by:` field, the rows where it is null form their own key.
        "group(people, by: {age}, into: {n: count(it)})",
        "group(people, by: {a: {b: age}}, into: {n: count(it)})->a",
        "group(xs->{k: mark}, by: {k}, into: {n: count(it)})",
        "group(flatten(xs->[people])->{a: age}, by: {a}, into: {n: count(it)})",
        "group(people, by: {scores}, into: {n: count(it)})",
        "group(people, by: {address}, into: {n: count(it)})->address",
        "group(people, by: {name}, into: {c: count(age)})->c",
        # Operators keep the null inner lists of a list of optional lists.
        "people->[scores] + five",
        # The pipe binds the whole value, null included.
        "mark | it + 1",
        # A filter keeps the elements as they are.
        "marks[true]",
        # flatten keeps the elements as they are.
        "flatten(xs->[marks])",
        # A lift repeats values, nulls included.
        "rows->{a: mark}",
        "{a: mark}",
        # `??` takes the fallback where the value is null.
        "mark ?? 0",
        "five ?? 0",
        "mark ?? 1.5",
        "price ?? 1",
        "mark ?? five",
        "mark ?? five ?? 0",
        "(rows ?? {f: 0})->f",
        "people->(age ?? 0)",
        "people->age ?? 0",
        # Where `??` falls among the other operators.
        "flag ?? false or true",
        "flag ?? not 1 = 2",
        "flag ?? (not 1 = 2)",
        "five ?? 0 > 3",
        "five ?? 0 = 5",
        "3 < five ?? 0",
        "marks ?? 0 > 5",
        "marks[it ?? 0 > 5]",
        "people->(age ?? 0 = 0 or age ?? 0 > 30)",
        "xs->(it > max(xs[it > 5]) ?? 0)",
        "flag ?? true and false",
        "not flag ?? false",
        "flag ?? (not true)",
        "five ?? 0 * 2",
        "mark ?? five ?? 0 + 1",
        "five ?? 0 | it + 1",
        # has_value tests one value or one list per row; it does not lift.
        "has_value(mark)",
        "has_value(five)",
        "has_value(ys)",
        "has_value(zs)",
        "people->(has_value(scores))",
        # `!` makes a present value present in the type.
        "five!",
        "five! + 1",
        "zs!",
        "r5!.f",
        "(r5!).f",
        "xs->(five!)",
        # A keyless `x!` is named like `x`.
        "{five!}",
        "{r5!.{f}}",
        "five!=5",
        # The examples of docs/language/optional-values.md; `rows->(f ?? 0)` is
        # an annotation error there.
        "rows->(f ?? 0)",
        "rows[(f ?? 0) > 0]",
        "rows[has_value(it)]",
        # `!` on a list's elements.
        "marks[has_value(it)]!",
        # Values from an enclosing context, optional fallbacks, pipes, group.
        "xs->(mark ?? it)",
        "xs->(has_value(ys))",
        "marks ?? mark",
        "five ?? price",
        "rows ?? r",
        "s_null ?? s",
        "mark | it ?? 0",
        "zs | has_value(it)",
        "zs | it!",
        "group(people, by: {a: age ?? 0}, into: {n: count(it)})",
        "people[has_value(scores)]->[scores!]",
        "grid!",
        "flatten(grid!)",
        # Errors in queries with optional values.
        "xs + marks",
        "mark[true]",
        "rows[f > 0]",
        # Aggregates other than count take elements that are not optional.
        "sum(marks)",
        "min(marks)",
        "sum(people->age)",
        "any(marks->(it > 0))",
        "group(people, by: {name}, into: {s: sum(age)})",
        # `??`, has_value and `!` resolve the outermost `?` going inward from
        # the enclosing context: on a list that is not optional, the first
        # optional level inside it; with nothing optional, an error.
        "xs ?? 0",
        "1 ?? 0",
        "marks ?? 0",
        'mark ?? "none"',
        "has_value(1)",
        "has_value(marks)",
        "xs!",
        "1!",
        "marks!",
        "five!!",
        "has_value(mark!)",
        "mark ?? 0 ?? 1",
        "mark ?? xs",
        "ys ?? 0",
        "r5 ?? {f: mark}",
        "r5 ?? {f: 1.5}",
        # Structs whose list fields have different alignments are different types.
        "s_null ?? {g: mark, marks: xs}",
        "group(people, by: {name}, into: {s: sum(age ?? 0)})",
        "group(people, by: {name}, into: {s: has_value(age)})",
        "count(marks!)",
        "has_value(nested)",
        "nested!",
        "nested ?? 0",
        "has_value(deep)",
        "deep!",
        "rows->f ?? 0",
        "has_value(rows)",
        "rows!->f",
        "rows ?? r5",
        "marks ?? 1.5",
        "sum(marks ?? 0)",
        "marks | it ?? 0",
        "[mark, five] ?? 0",
        "has_value(people->[scores])",
        "people->[scores] ?? 0",
        "people->age ?? mark",
        "people[has_value(age)]->age!",
        "marks[has_value(marks)]",
        # One level is resolved: on an optional list of optional elements,
        # the list.
        "has_value(transcripts->[marks])",
        "[transcript.marks, s_null.marks]!",
        "[transcript.marks, s_null.marks]!!",
        "transcripts->[marks] ?? 0",
        "transcripts->[marks ?? 0]",
        # A fallback lifted to elements, from rows of different sizes.
        "people->[marks ?? age]",
        "transcripts->[marks ?? count(marks)]",
        "xs->[marks ?? it]",
        "marks->[marks ?? it]",
        # Error values in the elements resolved, and in the fallback.
        "([transcript.marks, s_null.marks]!) ?? 0",
        "has_value([transcript.marks, s_null.marks]!)",
        "[mark!, five] ?? 0",
        "people->[marks ?? age!]",
        "[five] ?? mark!",
        "marks[false] ?? (mark!)",
        # More than one level in.
        "[marks] ?? 0",
        "[marks, marks] ?? mark",
        "transcripts!->[marks] ?? 0",
        "has_value([ys])",
        "people->[has_value(people->age)]",
        "group(people, by: {name}, into: {s: age!})",
        # A list fallback on a list's elements is `??` on lists.
        "marks ?? xs",
        "marks ?? marks",
        "nested ?? xs",
        # `!` on a null value is an execution error.
        "mark!",
        "ys!",
        "people->(age!)",
        # A failing kernel gives an error value; only an error the result
        # holds is raised. `and` and `or` drop an error on either side where
        # the other side decides; `??` drops its fallback's error where the
        # value is present.
        "false and 1 // 0 = 1",
        "1 // 0 = 1 and false",
        "true or 1 // 0 = 1",
        "1 // 0 = 1 or true",
        "1 // 0 = 1 and true",
        "false or 1 // 0 = 1",
        "flag and 1 // 0 = 1",
        "true and (false or 1 // 0 = 1)",
        "{a: false and 1 // 0 = 1}",
        "{a: true, b: a and a}",
        "has_value(flag) and flag!",
        "mark | has_value(it) and it! > 0",
        "five ?? 1 // 0",
        "mark ?? 1 // 0",
        "mark ?? five ?? 1 // 0",
        "people->(age ?? 1 // 0)",
        "xs->(it != 2 and 10 // (it - 2) > 0)",
        "xs->(it = 2 or 10 // (it - 2) > 0)",
        "xs->{a: it != 2, b: a and 10 // (it - 2) > 0}",
        "xs->(it > 1 and (it | it > 2))",
        "people->(has_value(age) and age! > 30)",
        "rows[has_value(it) and it!.f > 0]",
        "people[has_value(age) and age! > 30]->name",
        "people->(has_value(age) and count(xs[it < age!]) > 0)",
        "people->[has_value(age) and xs->(it < age!)]",
        "people->(has_value(scores) and count(scores!) > 1)",
        "group(people->{a: age}, by: {k: has_value(a) and a! > 30}, into: {n: count(it)})",
        # A single value on one side of `and` or `or` is decided per element
        # of a list on the other side, but a list that fails as a whole has
        # no elements to decide.
        "xs->(it > 5) and 1 // 0 = 1",
        "xs[false]->(it > 1) and 1 // 0 = 1",
        "true or xs->(1 // (it - 2) > 0)",
        "has_value(ys) and ys!->(it > 0)",
        "ys!->(it > 0) and false",
        "people->[has_value(scores) and scores!->(it > 0)]",
        "people->(has_value(scores) and any(scores!->(it > 3)))",
        "has_value(zs) and zs!->(it > 0)",
        # An error the result does not hold is not raised.
        "(xs->(1 // (it - 2)))[false]",
        "xs->(1 // (it - 2))->(5)",
        "xs->{a: 1 // 0}->{b: 1}",
        "{a: 1 // 0, b: 2}.b",
        "people->{name, s: scores!}->name",
        "group(xs->{a: it, b: 1 // (it - 2), c: it}, by: {a}, into: {s: sum(c)})",
        "{n: count(xs), s: xs->(1 // (it - 2))}",
        "(xs->(1 // (it - 2)))[it > 0]",
        # These pass an error value through a cast without a conversion
        # (`x!`, or an optional step's frames).
        "r5.{a: 1 // 0, b: 2}.(b)",
        "r5.{a: 1 // 0, b: 2}.{b}",
        "(r5.{a: 1 // 0, b: 2})!.b",
        "rows->{a: 1 // 0, b: 2}->{b}",
        "(zs->(1 // (it - 1)))![false]",
        "count((zs->(1 // (it - 1)))!)",
        "zs->(1 // (it - 1)) | count(it!)",
        "(zs->(1 // (it - 1)))!->(5)",
        # A step on a list that fails as a whole fails: its rows are unknown.
        "people->[(scores!)->(5)]",
        "flatten(people->[scores!])",
        # A result that holds an error element raises.
        "group(rows!, by: {k: 1})",
        # An operator with a null operand and a failing one fails; a value
        # lifted onto a null or empty list is not computed.
        "mark + 1 // 0",
        "people->(age * 0 + (age ?? 0) // (age ?? 0))",
        "people->(age * 0 + age!)",
        "has_value(mark + 1 // 0)",
        "people->[scores + age!]",
        "ys + 1 // 0",
        "xs[false] + 1 // 0",
        # `count` does not read its elements; `any` and `all` join theirs by
        # `or` and `and`; other aggregates fail on a failing element.
        "count(xs->(1 // (it - 2)))",
        "count(xs->[xs->(1 // (it - 2))])",
        "count(people->(age!))",
        "people->(count(scores!))",
        "any(xs->(1 // (it - 2) > -5))",
        "any(xs->(10 // (it - 1) > 0))",
        "all(xs->(1 // (it - 2) > 5))",
        "any(xs->(1 // (it - 2) > 5))",
        "sum(xs->(1 // (it - 2)))",
        "max(xs->(1 // (it - 2)))",
        "min(xs->(1 // (it - 2)))",
        "avg(xs->(1 // (it - 2)))",
        # A failing filter predicate or `group` key fails, even where no row
        # would be kept; over no rows, there is nothing to fail.
        "count(xs[1 // (it - 2) > 0])",
        "count(group(xs->{a: it}, by: {k: 1 // (a - 2)}))",
        "xs[it > 5][1 // 0 = 1]",
        "count(group(xs[it > 5]->{a: it}, by: {k: 1 // 0}))",
        # An error on the left of `??` counts.
        "(mark + 1 // 0) ?? 3",
        # `min`, `max` and `avg` give null for an empty list.
        "max(xs[false])",
        "max(xs[false]) ?? 0",
        "has_value(max(xs[false]))",
        "max(xs[false])!",
        "max(xs[false]) + 1",
        "xs->(it + max(xs[false]))",
        "sum(xs->(max(xs[it > 5])))",
        "sum(xs->(max(xs[it > 5]) ?? 0))",
        # Aggregates, group and flatten of an optional list are null where
        # the list is null.
        "count(zs)",
        "count(ys)",
        "count(empty_zs)",
        "sum(zs)",
        "sum(ys)",
        "count(grid)",
        "people->(count(scores))",
        "people->{name, total: sum(scores)}",
        "people->(sum(scores) ?? 0)",
        "has_value(count(ys))",
        "min(ys)",
        "max(zs)",
        "avg(ys)",
        "people->(min(scores))",
        "people->(max(scores))",
        "single(ys)",
        "single(zs)",
        # Its elements are checked as for a present list: these are
        # annotation errors.
        "any(zs)",
        "sum(grid)",
        "sum(opt_rows)",
        "people->{s: any(scores)}",
        # `flatten` and `group` of an optional list are null where it is.
        "flatten(grid)",
        "xs->[flatten(grid)]",
        "group(opt_rows)",
        "group(opt_rows, by: {k}, into: {n: count(it)})",
        "group(opt_rows, by: {z: count(zs)})",
        # The same reached through steps on optional values.
        "any(zs->(it > 1))",
        "s_null.(count(marks))",
        "r.(count(ys))",
        "zs->(count(ys))",
        "count(transcript.marks)",
        "group(ys->{v: it}, by: {v})",
        "group(zs->{v: it}, by: {v}, into: {n: count(it)})->n",
        "people->[group(scores->{v: it}, by: {v}, into: {n: count(it)})]",
        "people->[flatten(scores->[xs])]",
        "group(ys->{v: it}, by: {w: v * 2}, into: {n: count(it), t: sum(v)})",
        "flatten(ys->[nested])",
        "flatten(zs->[nested])",
        # Steps inside `by:` and `into:` of a group of an optional list.
        "group(opt_rows, by: {e => k: e.k})",
        "group(opt_rows, by: {k2: it.k})",
        # An error in a null row is dropped; for a present list it stays.
        "group(ys->{v: it}, by: {w: 1 // 0})",
        "group(zs->{v: it}, by: {w: 1 // 0})",
        # `group` of a list with optional elements is not supported yet.
        "group(rows)",
        "group(people->{a: address}->a)",
        # `??` on two lists, whatever their elements.
        "zs ?? xs",
        "ys ?? zs",
        "zs ?? rows",
        "zs ?? marks",
        "zs ?? grid",
        # `single` gives its one element as it is, null included; the lists
        # it keeps may still be null.
        "single(marks[(it ?? 0) = 8])",
        "single(marks[not has_value(it)])",
        "single(marks[not has_value(it)]) ?? 3",
        "has_value(single(marks[not has_value(it)]))",
        "single(rows)",
        "single(rows[not has_value(it)])",
        "single(transcripts[not has_value(it)])",
        'single(people[name = "Bo"]).scores',
        'single(people[name = "Bo"]->[scores])',
        'single(people[name = "Ada"]->address)',
        "single(nested)",
        "people->(single(scores))",
        "single(ys)",
        'people->[single(people[name = "Bo"]->[scores])]',
        'has_value(single(people[name = "Bo"]->[scores]))',
        'single(people[name = "Ada"]->[scores])!',
    ],
)


# `??`, has_value and `!` on a list that is not optional resolve its optional
# elements, as resolving the field in each element of the list it is read from
# does (docs/language/resolving-optional-values.md). A projection over the
# optional elements themselves skips the missing ones, so it cannot resolve
# them: `marks->(it ?? 0)` is an error.
RESOLVING_OPTIONAL_EQUIVALENCES = Equivalences(
    "resolving_optional_equivalences",
    EquivalenceKind.TYPE_AND_RESULT,
    OPTIONAL,
    [
        ("people[has_value(age)]->age!", "people[has_value(age)]->(age!)"),
        ("has_value(people->age)", "people->(has_value(age))"),
        ("people->age ?? -1", "people->(age ?? -1)"),
    ],
)


OPTIONAL_STEP_QUERIES = Queries(
    "optional_steps",
    OPTIONAL,
    [
        # A step on an optional value skips null: the body is evaluated
        # where the value is present, and the result is null where it is
        # null.
        "r.(f)",
        "r5.(f)",
        "r.{f}",
        "r5.{f, g: f + 1}",
        "r.(xs)",
        "r5.(xs->(it + f))",
        "s.(marks)",
        "s_null.(marks[it > 1])",
        "ys->(it + 1)",
        "zs->(it + 1)",
        "empty_zs->(it + 1)",
        "ys[it > 1]",
        "zs[it > 1]",
        "zs[it > 1]->(it * 10)",
        "opt_rows->{k}",
        "opt_rows[k > 0]->k",
        "people->[scores->(it * 2)]",
        "people->[scores[it > 3]]",
        "people->[scores->(it)]",
        "people->{name, top: scores[it > 3]}",
        "rows->(it.(f))",
        "marks->(it.(it + 1))",
        "people->(address.(city))",
        "customer.(address.(city))",
        "transcripts->[it.(marks)]",
        "transcript.(marks ?? 0)",
        "zs->(mark)",
        "ys->(five!)",
        "ys->(mark!)",
        "people->[scores->(five! + it)]",
        "xs->[ys->(it + 1)]",
        "xs->(r.(f))",
        "r.(has_value(mark))",
        "r.(mark ?? 0)",
        "zs | it->(it + 1)",
        # In a row where the value is null, what is lifted into the body and
        # what it computes, errors included, give way to null.
        # A present list there holds the null lifted in: a filter, an
        # aggregate or `group` over it gives way to null too.
        "r.(xs[it > f])",
        "r.{f, t: xs[it > f]}",
        "rows->[it.(xs[it > f])]",
        "r.(sum(xs->(it + f)))",
        "r.(max(xs->(it + f)))",
        "r.(avg(xs->(it + f)))",
        "r.(any(xs->(it > f)))",
        "r.(all(xs->(it > f)))",
        "rows->(it.(sum(xs->(it + f))))",
        "r.(q => group(xs->{a: it, b: q.f}, by: {a}, into: {n: count(it), s: sum(b)}))",
        "r.(q => group(xs->(q), by: {f}))",
        "r.(q => xs->(q) | group(it, by: {z: 1}))",
        "xs->(r.(mark!))",
        "xs->(r.(1 // 0))",
        "xs->(r.({a: mark!}))",
        "r.(group(xs->{a: it, b: f}, by: {a}))",
        "r.(group(xs->{a: it}, by: {k: f}))",
        "r.(flatten(xs->[xs->(f)]))",
        "people->[address.(flatten(xs->[xs->(city)]))]",
        "people->[address.(group(xs->{a: it}, by: {a}, into: {n: count(it), c: city}))]",
        "r.(max(xs[false]->(f)))",
        "r.(xs[false]->(f) | max(it))",
        "transcript.{a: count(marks), *}.(marks)",
        "s_null.(marks->(g ?? it))",
        "s_null.(has_value(g))",
        "people->(address.{c: city, n: name})",
        # A projection over a list of optional lists skips the null inner
        # lists and binds each present one; a filter on the outer list binds
        # each as it is. A step on the inner lists skips the null ones.
        "nested->[it]",
        "nested[has_value(it)]",
        "nested->{n: it}",
        "nested->[(it)->(it + 1)]",
        "people->[scores->{s: it}]",
        "transcripts->[marks->{a: it}]",
        "deep->[it->[it]]",
        "deep->[(it)->[(it)->(it + 1)]]",
        "xs->[people->[scores->(it)]]",
        "grid->[(it)->(it + 1)]",
        # A null list before the walked one stays null.
        "ys->[(xs)->(it + 1)]",
        "ys->[(xs)[it > 1]]",
        "ys->[(xs)->{a: it}]",
        "ys->[(xs)->(mark!)]",
        "ys->[(nested)->[(it)->(it + 1)]]",
        # A step after a filter, a parenthesized start, a pipe, and siblings.
        "people->[scores[it > 3]->(it * 2)]",
        "(nested->[it])->[it]",
        "nested | it->[(it)->(it + 1)]",
        "people->[scores[false]->(1 // 0)]",
        "people->{s: scores[it > 3], n: scores->(it + 1)}",
        # Field access is a step too.
        "customer.address.city",
        "r5.f",
        "s_null.g",
        "transcript.marks",
        "people->address->city",
        "r.f",
        "s.g",
        "s_null.marks",
        'customer.address.city ?? "none"',
        "r.f ?? 0",
        "has_value(transcript.marks)",
        "people->address->{city}",
        # A step skips a null element, so `it` is present there and `it ?? 0`
        # is an error.
        "people->age->(it ?? 0)",
        "marks->(it)->(it ?? 0)",
        # The same bodies where the value is present: what they compute,
        # errors lifted in included, is the result.
        "r5.(sum(xs->(it + f)))",
        "r5.(max(xs->(it + f)))",
        "r5.(flatten(xs->[xs->(f)]))",
        "r5.(q => group(xs->{a: it, b: q.f}, by: {a}, into: {n: count(it), s: sum(b)}))",
        "r5.(1 // 0)",
        "r5.(mark!)",
        # A projection skips a list's missing elements too: inside, `it` is
        # present, and a missing element gives null. A filter sees every
        # element as it is.
        "marks->(it * 2)",
        "marks->{m: it}",
        "rows->(f * 2)",
        "rows->{f, g: f + 1}",
        "nested->(count(it))",
        "marks[has_value(it)]->(it * 2)",
        # A projection cannot resolve a missing element: inside, `it` is
        # present, so these are annotation errors. Resolve the list instead,
        # as in `marks ?? 0`.
        "marks->(it ?? 0)",
        "marks->(has_value(it))",
        "marks->(it!)",
        "nested->(has_value(it))",
        "people->(marks->(it ?? age))",
        "rows->(it!).f",
        # Structs over a list's optional values are optional, and `group`
        # over optional elements is not supported yet.
        "group(marks->{m: it}, by: {m})",
        # What is lifted into a missing element's row is dropped, errors
        # included.
        "marks[not has_value(it)]->(mark!)",
        # An error value in a list's element matters only where the body reads
        # it, whether the list's elements are optional or not.
        "[mark, 1 // 0]->(5)",
        "[five, 1 // 0]->(5)",
        "[mark, 1 // 0]->(it + 1)",
        # A body applies to a present value: its fields keep their own types.
        "r.(f ?? 0)",
        "r.(it!)",
        "ys->(it!)",
        "ys[it ?? true]",
    ],
)


CAST_QUERIES = Queries(
    "casts",
    CASTS,
    [
        # Ints and floats mixed: what implicit and explicit casts change or
        # must keep.
        # An int above 2^53 compared with a float: the int is rounded to a
        # float first.
        "big = 9007199254740992.0",
        "big != 9007199254740992.0",
        "big < 9007199254740992.0",
        "big <= 9007199254740992.0",
        "big > 9007199254740992.0",
        "big >= 9007199254740992.0",
        "9007199254740993 = 9007199254740992.0",
        # An int that rounds up to the float it is compared with.
        "9007199254740995 < 9007199254740996.0",
        "rows[big > 9007199254740992.0]",
        # An int above 2^53 in arithmetic: `/` of two ints stays exact, by a
        # signature of its own.
        "big + 0.5",
        "big * 1.0",
        "big / 3",
        "big // 2",
        "rows->(mark + big)",
        # Where an implicit cast shows in the plan.
        "rows->(weight * 2)",
        "rows->weight * 2",
        "rows->(bonus ?? weight)",
        # `single` gives one element, which is cast like any other value.
        "single(rows[mark = 7]->mark) + 0.5",
        "avg(single(xss[count(it) = 1]))",
        "single(rows[mark = 7]->bonus) ?? 1.5",
        # The cast and the lifts around it: a list cast before a literal is
        # lifted onto it, either side; a literal lifted to its row then lifted
        # again by the operator; an outer name lifted to its row; a nested
        # list; and two reads of one field.
        "rows->mark * 0.5",
        "0.5 * rows->mark",
        "2 * rows->weight",
        "rows->[rows->weight * 2]",
        "rows->(big * 0.5)",
        "rows->[xss * weight]",
        "xss * 0.5",
        "xss->[it * 0.5]",
        "rows->(mark * 0.5 + mark)",
        # Each operator on int, float and mixed operands.
        "1 + 1.5",
        "7 / 2",
        "1 = 1.0",
        "2.0 = 2",
        "rows->(mark + weight)",
        "rows->(mark - 0.5)",
        "rows->(mark / 2)",
        "rows->(mark // 2)",
        "rows->(mark % 3)",
        "rows->(weight % 1)",
        "rows->(mark < weight)",
        "rows->(mark = weight)",
        "rows->(mark = 7.0)",
        "rows->(weight != 0.5)",
        "rows->(-weight)",
        # Rejected: no implicit conversion makes these fit.
        "rows->(weight // 2)",
        "rows->(mark // 2.0)",
        "{a: 1} = {a: 1.0}",
        "rows->(bonus ?? code)",
        "visits->(it.a ?? 0)",
        # Aggregates. `avg` of ints converts each int.
        "sum(rows->mark)",
        "sum(rows->weight)",
        "avg(rows->mark)",
        "avg(rows->weight)",
        "min(rows->weight)",
        "max(rows->mark)",
        "sum(rows[false]->mark)",
        # The sum of no floats is the float `0.0`.
        "sum(rows[false]->weight)",
        "rows->(sum(rows[false]->weight))",
        "sum(rows[false]->weight) = 0",
        "avg(rows[false]->mark)",
        "xss->(avg(it))",
        "count(rows) * 0.5",
        "sum(rows->weight) / count(rows)",
        "rows | sum(it->weight) + count(it)",
        "rows->(mark * sum(rows->weight))",
        "rows->mark | avg(it)",
        "group(rows, by: {code}, into: {m: avg(mark)})",
        "min(rows[false]->weight) ?? 0",
        # `??` with ints on both sides, then an int on one side and a float on
        # the other.
        "rows->(bonus ?? 0)",
        "rows->(bonus ?? 0.5)",
        "rows->((bonus * 1.0) ?? 1)",
        "rows->((bonus * 1.0) ?? big)",
        # Null through a mixed operator, or `!` raising.
        "rows->(bonus + 0.5)",
        "rows->(bonus * weight)",
        "rows->(bonus! * 0.5)",
        # Filters, group keys, struct fields and binders.
        "rows[weight > 1]",
        "rows[mark > 7.5]",
        "rows[mark < weight * 10]",
        "xss->[it[it > 1.5]]",
        "group(rows, by: {weight})",
        "group(rows, by: {k: mark * 1.0})",
        "group(rows, by: {k: bonus ?? weight})",
        "group(rows, by: {code}, into: {s: sum(weight) + count(it)})",
        "{a: 1, b: a * 0.5}",
        "rows->{name, w: weight + mark}",
        "rows->(r => r.weight * 2)",
        "xss->[it->(it * 0.5)]",
        # Unary minus on lists, optional ones included.
        "-xss",
        "-zs",
        "-zn",
        "-ys",
        # A mixed operator on an optional list, and on a null one.
        "ys * 0.5",
        "zn * 0.5",
        "zs * 0.5",
        # Literal forms, whose types the type catalog declares.
        "1e3",
        "1.5e-3",
        ".5",
        "5.",
        "007",
        "-0.0",
        # An int, 10^400, beyond the range of a float.
        "1" + "0" * 400 + " + 0.5",
        "1" + "0" * 400 + " < 0.5",
        # A step on an optional value: in `visits`, `a`, `b` and `c` may be null.
        "visits->(it.a.b.c ?? 0)",
        "visits->(it.a.b.c!)",
        # `??` on a list, not implemented yet (docs/language/resolving-optional-values.md).
        "zs ?? ys",
    ],
)


EXPLICIT_CAST_QUERIES = Queries(
    "explicit_casts",
    CASTS,
    [
        # Casting the element or a whole list, adding a `?`.
        "rows->mark::list(float)",
        "rows->(mark::float)",
        "rows->(code::?int)",
        "rows->mark::list(float)?",
        "rows->(mark::text)",
        "rows->(mark::float?)",
        "rows->mark::list(int)?",
        "visits->a::list(int)",
        "rows->mark::list(float?)",
        "rows->(mark::int)",
        "rows->(mark::float::int::text)",
        # A failed conversion: an error value, or null under `::?`.
        "rows->(weight::int)",
        "rows->(weight::?int)",
        "rows->weight::?list(int)",
        "rows->((weight * mark)::?int)",
        "(rows->(weight * mark))::?list(int)",
        "rows->((weight * 2)::int)",
        "(1e308 * 10.0)::?int",
        # Conversions of literals.
        "2.0::int",
        "true::text",
        "(-7)::text",
        "true::int",
        '"1.0"::float::int',
        "-1::text",
        "int::text",
        # Optional values: a `?` the target leaves out fails the value where it is null.
        "rows->(bonus::float?)",
        "rows->(bonus::?float)",
        "rows->(bonus::float)",
        "rows->(bonus!::float)",
        "rows->bonus!::list(float)",
        "rows->(bonus.(it::float))",
        "rows->(mark::?int!)",
        "rows->(weight::?int ?? 0)",
        "rows->(mark::int??)",
        "1::(int?)",
        "rows->(bonus::?int)",
        "rows->bonus::list(int)",
        "rows->bonus::?list(int)",
        "rows->bonus::list(float)?",
        "rows->(bonus::float ?? 0.5)",
        "count(rows->(bonus::?float))",
        # Optional lists and lists with optional elements.
        "zs::list(float?)?",
        "zs::?list(float?)",
        "zn::list(float?)?",
        "zs::list(float?)",
        "zs::?list(float)",
        "ys::list(float)?",
        "zn::list(float)",
        "zn::?list(float)",
        "zn::list(float?)",
        "zn::?list(float?)",
        "zs::list(float)?",
        "ys::list(float)",
        "ys::?list(float)",
        "ys::list(float?)",
        "ys::list(float?)?",
        "ys::?list(float?)",
        "[1, 2]::list(float?)",
        "xss::list(list(float?))",
        "xss::list(list(float?))?",
        "rows->[zs::list(int)]",
        "zs->(it::float?)",
        "zn->(it::float?)",
        # Nested lists: the target names every level.
        "xss::list(list(float))",
        "xss::list(float)",
        "xss->[it::list(float)]",
        "xss->[it->(it::float)]",
        "rows->[xss::list(list(float))]",
        "posts->[tags->(it::text)]",
        "[[0.5], [1.0][false], [2.0]]::?list(list(int))",
        "[[0.5], [1.0][false], [2.0]]->[it::?list(int)]",
        "[1, 2]->(it::float)",
        "[]::list(int)",
        # Nulls inside a value: kept where the target has a `?`, a failure of
        # the value where it has none; a failing conversion fails the value
        # whatever else it holds.
        "rows->[[weight * 2, bonus * 1.0]::list(int?)]",
        "rows->[[weight * 2, bonus * 1.0]::list(int)]",
        "rows->[[weight * 2, bonus * 1.0]::?list(int)]",
        "rows->[[weight * (mark - 6), bonus * 1.0]::?list(int?)]",
        "rows->[[weight * (mark - 6), bonus * 1.0]::list(int?)]",
        "rows->[[mark, bonus]::?list(int)]",
        # A cast that does not fit its value.
        "rows->code::?int",
        "rows::list(int)",
        "rows->(mark::mark)",
        # Empty and filtered lists; a failure replaces what it casts.
        "rows[false]->(weight::int)",
        "rows[false]->(mark::float)",
        "count(rows->(weight::int))",
        "count(rows->weight::list(int))",
        "count(rows->(1 // (mark - 7))::?list(float))",
        "(rows->(1 // (mark - 7)))::list(int)?",
        # A cast fails on an error value only where it reads it.
        "count((zs->(1 // (it - 1)))!)",
        "count(zs->(1 // (it - 1))::list(int?))",
        "count(rows->(1 // (mark - 7))::list(int))",
        "count(rows->(1 // (mark - 7))::list(float))",
        "count(xss->[it[1 // (it - 3) > 0]]::list(list(float)))",
        "count(xss->[it[1 // (it - 3) > 0]]::list(list(int)))",
        "rows->(bonus // (mark - 7))::?list(int)",
        "rows->(bonus // (mark - 7))::?list(float)",
        "has_value(rows[mark = 7]->(bonus // (mark - 7))::?list(int))",
        "has_value(rows[mark = 7]->(bonus // (mark - 7))::?list(float))",
        # A cast among other operators and steps.
        "rows->{mark::text}",
        "rows->(mark::float + 1)",
        "rows[mark::float > 7.5]",
        "group(rows, by: {k: mark::text})",
        "rows->mark | it::list(float)",
        "rows->(big::float)",
        # The target is evaluated while the plan is built.
        "{t: float, v: 1::t}",
        "{t: float}.(1::t)",
        "1::single([float])",
        "rows->(1::single([float]))",
        "rows->({t: float}.(mark::t))",
        "[1, 2]->[float | t => rows->(mark::t)]",
        "rows->(1::single([float][count([1, 2]->(float)) > 1]))",
        # A target that depends on its row or reads data, or is not a type.
        "[int, float]->(1::it)",
        "[int]->(1::it)",
        "rows->(mark::single(rows->(float)))",
        "{int: 1}.(2.0::int)",
        "1::list(int? ?)",
        # `group`'s `into:` reads its rows through the group's value.
        "group([{t: float, n: 1}], by: {n}, into: {v: 1::single(t)})",
        "group([{t: float, n: 1}, {t: int, n: 2}], by: {n}, into: {v: 1::single(t)})",
        "group([{t: float, n: 1}], by: {n}, into: {v: 1::single(it->(float))})",
        "group([{t: float, n: 1}], by: {n}, into: {g => v: 1::single(g->t)})",
        "group([{t: float, n: 1}], by: {n}, into: {c: count(it), v: 1::single([float][c > 0])})",
        "group([{t: float, n: 1}], by: {n}, into: {v: t | f => 1.0::single(f)})",
        "group([{t: float, n: 1}], by: {n}, into: {v: [1, 2]->(1::single(t))})",
        "group(rows, by: {code}, into: {v: weight::?list(int)})",
        "group(rows, by: {code}, into: {v: 1::float})",
        "group(rows, by: {code}, into: {v: weight::?list(float)})",
        # More casts among other steps.
        "rows->(bonus::?float?)",
        "rows->weight::list(int)",
        "rows[mark::float > 7.5]->name",
        '"1.0"::float',
        "rows->(1::(mark.(float)))",
    ],
)


LIST_LITERAL_QUERIES = Queries(
    "list_literals",
    CASTS,
    [
        # Elements in the written order; a bracket after a literal filters it.
        "[1, 2, 3]",
        "[3, 1, 2]",
        "[1, 2, 3][it > 1]",
        "[1, 2, 3,]",
        '["a"]',
        "[true, false]",
        "[1, 2]->(it * 10)",
        "[1, 2] | count(it)",
        "[1] [it > 0]",
        # Each element per row of the enclosing context `K`.
        "rows->[[mark, bonus ?? 0]]",
        "rows->[[mark, mark]]",
        "rows->[[1, 2]]",
        "rows[false]->[[mark]]",
        "rows->{a: mark, b: [a, 1]}",
        "rows->{xs: [mark, 1], inner: posts->{n: count(xs)}}",
        "rows->[r => [r.mark, r.mark]]",
        "rows | [it, it]",
        "rows->[xss | [count(it)]]",
        "posts->[tags->[[it, title]]]",
        'posts->[tags[any([it, title] = "p2")]]',
        "rows->{l: [mark, 1], m: l->(it + mark), n: [l, l]}",
        "group(rows, by: {code}, into: {g => n: [count(g), sum(g->mark)]})",
        "zn!->[[it, 1]]",
        "xss->[[it, it]]",
        "xss->[it->[[it, count(xss)]]]",
        # Optional elements make the list's element optional.
        "rows->[[mark, bonus]]",
        "rows->[[bonus, bonus]]",
        "rows->[[1, bonus]]",
        "[{a: 1}, {a: big}]",
        "rows->[[{b: bonus}, {b: 0}]]",
        # Elements that are lists, at different sizes, one empty; a list of
        # lists is not concatenated: `flatten` concatenates.
        "[[1, 2], [3]]",
        "[[1, 2], [3]]->(count(it))",
        "[[1, 2], [3][false]]",
        "[xss, [[4]]]",
        "[[[1]], [[2, 3], [4]]]",
        "[rows->mark, [1]]",
        "count([rows->mark, [1]])",
        "flatten([rows->mark, [1]])",
        "[ys, [3]]",
        "count([ys, [3]])",
        "flatten([ys, [3]])",
        "[ys, [3]]->(count(it))",
        "[zn, [3]]",
        # Struct elements, with list fields.
        "[{a: 1, b: 2}, {a: 3, b: 4}]",
        "[{a: 1, b: 2}, {a: 3, b: 4}]->a",
        'rows->[[{n: name, m: mark}, {n: "x", m: 0}]]',
        "posts->[[{t: tags}, {t: tags[true]}]]",
        "posts->[([{t: tags}, {t: tags[true]}])->[t]]",
        "[{l: [{m: [1]}]}, {l: [{m: [2, 3]}, {m: [4][false]}]}]->[l->[m]]",
        "visits->[[a, {b: {c: 1.5}}]]",
        "[{a: 1}, {a: 2}]->{*}",
        "group([{a: 1}, {a: 1}, {a: 2}], by: {a})",
        "group(rows, by: {k: [mark, 1]})",
        "group(rows, by: {code}, into: {ms: [count(it), 1]})",
        "group([1, 2], by: {v: it})",
        # Aggregates and operators.
        "rows->(max([mark, bonus ?? 0]))",
        "sum([1, 2, 3])",
        "sum(rows->[[mark, bonus]])",
        "rows[any([7, 9] = mark)]->name",
        "[1, 2] + 1",
        "-[1, 2]",
        "[1, 2] + [3, 4]",
        "xss->(it + it)",
        "{a: rows->mark, b: [a, a]->(it + a)}",
        "[1, 2] = [1, 2]",
        "[1]!",
        "has_value([1])",
        "ys ?? [0]",
        # An element that fails is an error value in the list.
        "[1, 1 // 0]",
        "{a: [1, 1 // 0], b: 2}.b",
        "[1 // 0][false]",
        "[1, 1 // 0][it > 0]",
        "count([1, 1 // 0])",
        "[zn!, [3]]",
        "count([zn!, [3]])",
        # Elements of different types; `[]` has no element type.
        "[1, 2.5]",
        '[1, "a"]',
        "[1, [2]]",
        "[xss, [1]]",
        "[{a: 1}, {b: 1}]",
        "[{a: 1, b: 2}, {b: 4, a: 3}]",
        "[{a: 1}, {a: 1, b: 2}]",
        "rows->([mark, rows->mark])",
        "[]",
        "rows->([])",
    ],
)


TYPE_VALUE_QUERIES = Queries(
    "type_values",
    CASTS,
    [
        # A type name's value is that type; `?` gives its optional type.
        "int",
        "float",
        "text",
        "bool",
        "timestamp",
        "int?",
        "bool?",
        "{t: int, u: text?}",
        "[int, text?]",
        "count([int, text])",
        # A type name implies a field's name; `?` implies none.
        "{int}",
        "{int?}",
        # A type is optional at most once.
        "(int?)?",
        "int ? ?",
        "[int, text?]?",
        "count([int, text?]?)",
        # Like any value, a type is lifted to the rows it is read in, and `?`
        # applies to each element of a list.
        "rows->(float)",
        "rows->(float)?",
        "rows[mark > 1000]->(int)?",
        "[[int], [text, bool]]?",
        "rows->{name, float}",
        "{a: int}.a?",
        # Any other name hides a type name: a sibling, a field, a binder.
        "{int: 1, b: int}",
        "{text: 1}.(text)",
        "1 | int => int",
        # `?` needs a type, and a type is never null.
        "1?",
        "rows->mark?",
        "int!",
        "int?!",
        "int = int",
        # `type`, `list` and `struct` are not names.
        "type",
        "list",
        "struct",
        # `list(T)` is the list type of items of type T; `?` applies to it.
        "list(int)",
        "list(int?)",
        "list(int)?",
        "list(list(text?))?",
        "(list(int)?)?",
        "{t: list(int), n: 1}.n",
        "{t: (list(int)?)?, n: 1}.n",
        "[list(int), int]",
        "{list(int)}",
        "list(int) = list(int)",
        # `list` is pointwise: a list of types gives a list of list types.
        "list([int, text])",
        "list([[int], [text]])",
        "count(list([int, text]))",
        "[int, text]->(list(it))",
        "list(rows)",
        "list({})",
        "list([])",
        "list((int?)?)",
        "list([int, text?]?)",
        "rows->(list(int))",
        "rows[mark > 1000]->(list(int))",
        # A call by name has the arguments of a function, a type each.
        "list(3)",
        "list()",
        "list(int, int)",
        "list(item: int)",
        "list([int] , [text])",
        # Bare `list` is not a name in scope; a field or binder called `list`
        # is an ordinary name and does not hide the function.
        "list?",
        "list(list)",
        "{list: 1}.list",
        "{list: 1}.(list(int))",
        "{list: int}.(list(list))",
        "1 | list => list(int)",
    ],
)

ERROR_QUERIES = Queries(
    "errors",
    UNIVERSITY,
    [
        "{x: 1, x: 2}",
        "{x: 1}.y",
        "{x: 1}.x.z",
        '"x" + 1',
        "true + 1",
        "7 // 2.0",
        "7.0 // 2",
        "7 / 2 // 3",
        '"a" * 2',
        '"a" % 2',
        "true % 2",
        '1 % "a"',
        '-"x"',
        "x",
        "{b: a, a: 1}",
        "{x: 1}.{b: c, c: 1}",
        "(42).{x}",
        "{x: 1}.{y}",
        "{x: 1}.{x: 1, x: 2}",
        "{x: 1, y: {z: 2}}.{z}",
        "{x: 1, y: 2}.{*, x: 99}",
        "{x: 1}.{x, x}",
        "{a: 1}.{}.{b: a}",
        "{x: 1}.{a: x + 1}.{b: x}",
        "{x: 1}.{a: x}.{x}",
        # A later step of a path does not see an earlier step's names.
        "courses->lectures->{week, s: staff_name}",
        "courses->lectures[week > count(labs)]->{week}",
        "{x: 1}.{y: 2, y}",
        # Keyless fields that imply the same name collide.
        "{x: students, x[cohort > 0]}",
        "students->{x: cohort, x[it > 0]}",
        "{x: 1}.{*, x}",
        "1 and true",
        "1 or true",
        "not 1",
        'not "x"',
        '1 < "a"',
        '"a" < "b"',
        "true < false",
        '1 = "a"',
        "1 = true",
        "{x: 1} = {x: 1}",
        "{x: 1}[x = 1]",
        "students[cohort]",
        "students->cohort + students[cohort >= 2024]->cohort",
        "courses->[lectures->week] + courses->[lectures[week > 1]->week]",
        # An operator cannot combine two lists, whatever their alignments.
        "students->cohort + students->cohort",
        "courses->{q: lectures->week + lectures->week}",
        "sum(courses->[lectures->week] * courses->[lectures->week])",
        "degrees->{x: years->[modules->credits] + years->year}",
        "group(results, by: {student_name})->{d: value->grade - value->grade}",
        "group(courses, by: {k: lectures->week + lectures->week})",
        "courses[any(lectures->week > 1 and lectures->week < 3)]",
        "courses->{a: lectures->week, b: a + a}",
        "courses->[lectures->week] + courses->title",
        "students->cohort = students->cohort",
        "students->cohort > 2023 and students->cohort < 2025",
        "(students->cohort)[cohort >= 2024]",
        # A table named inside its own filter is the whole table, a list per
        # element: write `students->cohort[it >= 2024]`.
        "(students->cohort)[students->cohort >= 2024]",
        'courses->[lectures[courses->staff_name = "Mead"]]',
        "(students->cohort)[value >= 2024]",
        "students[results->grade > 90]",
        # An operator between two lists is an error, whatever their cardinalities.
        "students->{c: cohort}->c + students->cohort",
        "degrees->{d: it, x: degrees->{a: d.years->year + years->year}}",
        # A filter or `group` of a value that is single per row.
        'courses->{x: title[title = "VLSI Design"]}',
        "courses->{x: lectures->{y: it[week > 1]}}",
        "courses->{x: lectures->{g: group(it)}}",
        "group({x: 1}, by: {x})",
        "group(students->cohort, by: {cohort})",
        "group(staff, by: {missing})",
        "group(staff, by: {title, title})",
        "group(staff, by: {*, title})",
        "group(results, by: {student_name})->{grade}",
        # The key's fields are not in `value` rows, and do not resolve across the
        # projection boundary.
        "group(results, by: {student_name})->{student_name, names: value->student_name}",
        "group(results, by: {student_name})->value->{student_name}",
        "group(staff, by: {value})",
        # A key named like an element field must be that field.
        "group(staff, by: {name: title})",
        "group(results, by: {grade: student_name})",
        "group(results, by: {grade: grade + 1})",
        "group(results, by: {g: grade + 1, grade: g})",
        "group(group(results, by: {student_name}), by: {value: student_name})",
        "group(staff, by: {title: name, title})",
        "group(staff, by: {value: title})",
        # ...including a key written without `name:`.
        "group(courses, by: {lectures->{week}})",
        "group(courses, by: {lectures[week > 1]})",
        "group(group(results, by: {student_name}), by: {*})",
        "group(results, by: {*, grade: grade})",
        # `by:` is a projection's struct: forward references fail.
        "group(results, by: {h: g + 1, g: grade})",
        "group(staff, by: title)",
        # Arguments are checked by the LQP builder, not the parser.
        "group(staff, by: {title}, by: {name})",
        "group(staff, staff, by: {title})",
        "group(by: {title})",
        "group(staff, key: {title})",
        # `into:` is evaluated per group: `value` is not a name, `into:` fields
        # cannot repeat a key, and `into:` is a struct. A nested step
        # rebinds `it`.
        "group(results, by: {student_name}, into: {v: value})",
        "group(results, by: {student_name}, into: {x: it->(r => it)})",
        "group(results, by: {student_name}, into: {student_name: count(it)})",
        "group(results, by: {student_name}, into: count(it))",
        "group(results, by: {student_name}, into: {x: it->{d: grade - avg(it.grade)}})",
        "group(results, by: {student_name}, into: {n: 1}, into: {m: 2})",
        "group(staff, by: {value: title}, into: {n: count(it)})",
        "count(42)",
        "sum(42)",
        "min(42)",
        "max(42)",
        "avg(42)",
        "count({a: 1})",
        "sum({a: 1})",
        "min({a: 1})",
        "max({a: 1})",
        "avg({a: 1})",
        "sum(students->name)",
        "min(students->name)",
        "max(students->name)",
        "avg(students->name)",
        "sum(students)",
        "min(students)",
        "max(students)",
        "avg(students)",
        "sum(students->{flag: cohort >= 2024}->flag)",
        "min(students->{flag: cohort >= 2024}->flag)",
        "max(students->{flag: cohort >= 2024}->flag)",
        "avg(students->{flag: cohort >= 2024}->flag)",
        "any(students->cohort)",
        "all(students->name)",
        "any(students)",
        "any(true)",
        "all(1 = 1)",
        "any(any(students->cohort > 0))",
        "count(lectures)",
        "count(cohort)",
        "sum(sum(students->cohort))",
        "sum(sum(flatten(courses->[lectures->week])))",
        "courses->{n: sum(sum(lectures->week))}",
        # An aggregate other than `count` needs scalar elements: over a nested
        # list, flatten first. The hint is given only when flattening would help.
        "sum(courses->[lectures->week])",
        "degrees->{c: sum(years->[modules->credits])}",
        "any(degrees->[years->[modules->credits]] > 20)",
        "group(courses, by: {staff_name}, into: {t: sum(lectures->[week])})",
        "sum(courses->[lectures->title])",
        "sum(courses->[lectures])",
        "degrees->{n: count(years)}->{m: count(n)}",
        # Function names are ordinary names outside call position...
        "count",
        "count.x",
        "count[1]",
        "{x: summary}",
        "group",
        "any",
        # ...and a call even when a field of that name is in scope.
        "{count: 1}.{n: count(count)}",
        # Only a known function can be called; a field cannot be called. The
        # name is resolved before the arguments, so the first unknown function
        # in source order is reported.
        "foo(1)",
        "foo(missing)",
        "COUNT(students)",
        "group_by(x)",
        "{x: 1}.{y: x(1)}",
        "{x: 1, y: x (1)}",
        "{f: 1}.{y: f\n(1)}",
        "foo(bar(1))",
        "{a: foo(1), b: bar(2)}",
        "baz(1) + count(foo(2))",
        # Arguments are checked by the LQP builder, not the parser.
        "count()",
        "sum()",
        "foo()",
        "count(students, students)",
        "count(students, by: {cohort})",
        "count(students, a: 1, a: 2)",
        "count(a: 1)",
        "foo(a: 1, a: 1)",
        # Duplicates in every kind of struct.
        "courses->{x: {a: 1, a: 2}}",
        "group(results, by: {student_name}, into: {n: 1, n: 2})",
        "group(results, by: {student_name}, into: {x: {a: 1, a: 2}})",
        # A step acts on the immediate elements of what it follows: here a list
        # of years per degree, so the predicate has a year per year, not one
        # bool per list; after `degrees->years`, `it` is one year; and a binder
        # holds a degree's list of years, so `y->[modules]` is a list of lists.
        "(degrees->[years])[year > 1]",
        "degrees->years->(count(it))",
        "(degrees->[years])->(y => group(y->[modules], by: {credits}))",
        # An error after a comment points at the offending text, not into the comment.
        "-- no such table\nnope",
        "students->{name, -- a comment\n  nope}",
    ],
)


FLAT_PATH_QUERIES = Queries(
    "flat_paths",
    UNIVERSITY,
    [
        # One value per element: the list has as many elements.
        "courses->title",
        "courses->(count(lectures))",
        "courses->{title}",
        # A list per element: its elements are added, one level per `->`.
        "courses->lectures",
        "courses->lectures->title",
        "courses->(lectures->title)",
        "degrees->years->modules->credits",
        "sum(degrees->years->modules->credits)",
        "count(courses->lectures)",
        # A list literal keeps one list per element.
        "courses->[lectures]",
        "courses->[lectures->title]",
        "courses->[c => c.title, c.staff_name]",
        "courses->[[lectures]]",
        "count(courses->[lectures])",
        "degrees->years->[modules->credits]",
        "courses->[lectures]->(count(it))",
        "courses->[lectures]->(it)",
        # Only one level is joined.
        "[[[1], [2, 3]], [[4]]]->(it)",
        "[[[1], [2, 3]], [[4]]]->(it)->(it)",
        "[[1, 2], [3]]->(it->(it * 2))",
        "[[1, 2], [3]]->[it->(it * 2)]",
        "[{a: 1, b: [10, 20]}, {a: 2, b: [30]}]->(r => b->{a: r.a, b: it})",
        # An element whose list is empty adds nothing.
        "courses->lectures[week > 2]",
        "courses->(lectures[week > 5])",
        "courses[false]->lectures",
        # A filter is on the whole value to its left.
        "courses->lectures[week > 1][week < 3]->title",
        "courses->(lectures[week > count(labs)])->title",
        "courses->title[count(it) > 0]",
        # Outer names and lists.
        "courses->(c => lectures->{course: c.title, week})",
        "courses->(students)",
        "courses->{title, titles: courses->lectures->title}",
        "students->(1)",
        # Inside a row the lists are joined per row.
        "degrees->{name, credits: years->modules->credits}",
        "degrees->{name, modules: years->[modules->code]}",
        "group(courses->lectures, by: {week}, into: {titles: it->title})",
        "group(courses, by: {staff_name})->value->lectures->week",
        "courses | it->lectures | it->week",
        # `.` reads one value.
        "term.name",
        'single(courses[title = "VLSI Design"]).lectures->title',
        "courses.title",
        "courses.(title)",
        "courses.{title}",
        "courses->(lectures.title)",
        "courses->{title, x: lectures.{title}}",
        "courses[lectures.week > 1]",
        "courses->lectures.title",
        "[courses]->title",
        "[courses]->(title)",
        "degrees->{y: [years]->year}",
        "term->name",
        "courses->title->(it)->x",
        "courses->lectures->{week, course: staff_name}",
        # A path in a struct's field or a later argument.
        "courses->{title, lectures->{title}}",
        "{lectures: courses->lectures}",
        "group(courses, courses->lectures)",
        "courses->[]",
    ],
)


FLAT_PATH_EQUIVALENCES = Equivalences(
    "flat_path_equivalences",
    EquivalenceKind.TYPE_AND_RESULT,
    UNIVERSITY,
    [
        # Grouping does not matter as long as each `->` follows a list.
        ("(courses->lectures)->title", "courses->(lectures->title)"),
        ("(degrees->years)->modules->code", "degrees->(years->modules->code)"),
        ("courses->lectures", "flatten(courses->[lectures])"),
        ("courses->lectures", "courses->[lectures]->(it)"),
        ("courses->title", "courses->(it.title)"),
        ("courses->[lectures]", "courses->([lectures])"),
        ("courses->{title}", "courses->({title})"),
        ("courses->lectures[week > 1]", "(courses->lectures)[week > 1]"),
        ("courses->lectures[week > 1]", "courses->(lectures[week > 1])"),
    ],
)


OPTIONAL_FLAT_PATH_QUERIES = Queries(
    "optional_flat_paths",
    OPTIONAL,
    [
        # A null element of a value step gives null.
        "rows->f",
        "rows->(f * 2)",
        "people->age",
        # A null list adds nothing: a null element's, or its own.
        "transcripts->marks",
        "transcripts->(marks)",
        "people->scores",
        "nested->(it)",
        "deep->(it)",
        "deep->(it)->(it)",
        "count(people->scores)",
        # A list literal is never null, but a null element has none.
        "transcripts->[marks]",
        "nested->[it]",
        "people->[scores]",
        "count(people->[scores])",
        # `->` on a null list gives null.
        "ys->(it + 1)",
        "ys->(xs)",
        "zs->(xs)",
        "s_null.marks->(it)",
        # A list has no fields, whether or not its elements are optional.
        "[opt_rows, opt_rows]->k",
        # A step that fails as a whole for one element fails the list.
        "xs->([1 // (it - 2)])",
        "count(xs->([1 // (it - 2)]))",
        "xs->(xs[1 // (it - 2) > 0])",
        "count(xs->[xs[1 // (it - 2) > 0]])",
        "xs->(xs[1 // (it - 2) > 0])[false]",
        # `.` on an optional struct, and on an optional list.
        "r.f",
        "r.(f + 1)",
        "ys.(it)",
    ],
)
