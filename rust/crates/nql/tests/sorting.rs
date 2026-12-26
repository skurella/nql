mod common;

use common::check;

#[test]
fn sorts_by_the_elements() {
    check(&[
        ("sort(xs)", "[1,1,2,3]"),
        ("sort(none)", "[]"),
        ("sort(marks)", "[2,8,null,null]"),
        ("sort(floats)", "[-2.5,2.5,Infinity,NaN]"),
        ("sort(customers.name)", r#"["Ada","Cy","bob"]"#),
        (
            "sort([{a: 1, b: 2}, {a: 1, b: 1}, {a: 0, b: 3}])",
            r#"[{"a": 0,"b": 3},{"a": 1,"b": 1},{"a": 1,"b": 2}]"#,
        ),
        ("grid.(sort(it))", "[[1,3],[],[2]]"),
        (
            "sort(5)",
            "annotation error: sort requires a non-singleton input",
        ),
        ("sort(grid)", "annotation error: sort key is not orderable"),
        (
            "sort(customers)",
            "annotation error: sort key is not orderable",
        ),
    ]);
}

#[test]
fn sorts_by_keys() {
    check(&[
        (
            "sort(people, by: {n: count(parents), name}).name",
            r#"["dad","loner","gran","mum","kid"]"#,
        ),
        (
            "sort(people, by: {n: desc(count(parents)), name}).name",
            r#"["kid","gran","mum","dad","loner"]"#,
        ),
        (
            "customers.(sort(orders, by: {total}).id)",
            "[[3,1,2],[],[4]]",
        ),
        (
            "customers.(sort(orders, by: {t: desc(total)}).id)",
            "[[2,1,3],[],[4]]",
        ),
        (
            "customers.(sort(orders, by: {o => t: desc(o.created)})[0].id)",
            "[1,null,4]",
        ),
        ("sort(grid, by: {n: count(it)})", "[[],[2],[3,1]]"),
        (
            "sort(customers, by: {t: top, name: desc(name)}).name",
            r#"["bob","Cy","Ada"]"#,
        ),
        // Equal keys keep their order.
        ("sort(customers, by: {top}).name", r#"["bob","Cy","Ada"]"#),
        (
            "sort(xs, by: {k: 1 // (it - 2)})",
            "execution error: division by zero",
        ),
        (
            "sort(xs, by: {k: 1 // (it - 2)})[:0]",
            "execution error: division by zero",
        ),
        ("count(sort(xs, by: {}))", "4"),
        // One value per element is a key too.
        ("sort(customers, by: name).name", r#"["Ada","Cy","bob"]"#),
        (
            "sort(customers, by: desc(name)).name",
            r#"["bob","Cy","Ada"]"#,
        ),
        (
            "sort(customers, by: count(orders)).name",
            r#"["bob","Cy","Ada"]"#,
        ),
        ("sort(xs, by: desc(it))", "[3,2,1,1]"),
        ("sort(marks, by: desc(it))", "[null,null,8,2]"),
        (
            "customers.(sort(orders, by: desc(total)).id)",
            "[[2,1,3],[],[4]]",
        ),
        (
            "sort(customers, by: orders)",
            "annotation error: sort key is not orderable",
        ),
        (
            "sort(customers, by: {orders})",
            "annotation error: sort key is not orderable",
        ),
    ]);
}

#[test]
fn a_direction_belongs_to_a_list() {
    check(&[
        ("sort(desc(xs))", "[3,2,1,1]"),
        ("sort(asc(desc(xs)))", "[1,1,2,3]"),
        ("sort(desc(marks))", "[null,null,8,2]"),
        // Kept by what gives back the list's own elements.
        ("sort(desc(xs)[it > 1])", "[3,2]"),
        ("sort(desc(xs)[1:])", "[2,1,1]"),
        ("sort(desc(xs).(it))", "[3,2,1,1]"),
        ("sort(desc(xs) | ys => ys)", "[3,2,1,1]"),
        ("sort(desc(marks)[has_value(it)]!)", "[8,2]"),
        ("{l: desc(xs)}.(sort(l))", "[3,2,1,1]"),
        (
            r#"sort(single(customers[name = "Ada"].(desc(orders.id))))"#,
            "[3,2,1]",
        ),
        ("customers.(sort(desc(orders.id)))", "[[3,2,1],[],[4]]"),
        // Dropped by values computed from the elements.
        ("sort(desc(xs) * 2)", "[2,2,4,6]"),
        ("sort(flatten([desc(xs)]))", "[1,1,2,3]"),
        ("max(desc(xs))", "3"),
        ("sort(customers.{t: desc(top)}.t)", "[1,1,2]"),
        // Per row, a value marks the list of the rows.
        ("sort(customers.(desc(top)))", "[2,1,1]"),
        ("desc(1)", "annotation error: 'desc' needs a list"),
        (
            "desc(grid)",
            "annotation error: 'desc' takes a list of values, but each element here is a list",
        ),
    ]);
}

#[test]
fn distinct_and_union() {
    check(&[
        ("distinct(xs)", "[3,1,2]"),
        ("distinct(marks)", "[null,8,2]"),
        ("distinct(none)", "[]"),
        ("distinct(grid)", "[[3,1],[],[2]]"),
        ("union(xs, [5, 1])", "[3,1,2,5]"),
        ("union_all(xs, [5, 1])", "[3,1,2,1,5,1]"),
        ("customers.(union(orders.id, [1]))", "[[1,2,3],[1],[4,1]]"),
        (
            r#"union(xs, ["a"])"#,
            "annotation error: 'union' takes two lists of the same type",
        ),
    ]);
}
