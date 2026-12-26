mod common;

use common::check;

const STEP: &str = "p => people[any(p.parents = name)]";

#[test]
fn walks_breadth_first_each_element_once() {
    let kid = r#"people[name = "kid"]"#;
    check(&[
        (
            &format!("recurse({kid}, {STEP}).name"),
            r#"["kid","mum","dad","gran"]"#,
        ),
        (
            &format!("recurse({kid}, {STEP}, max_depth: 1).name"),
            r#"["kid","mum","dad"]"#,
        ),
        (
            &format!("recurse({kid}, {STEP}, max_depth: 0).name"),
            r#"["kid"]"#,
        ),
        (
            &format!("recurse({kid}, {STEP}, distinct: {{n: length(name)}}).name"),
            r#"["kid"]"#,
        ),
        (
            &format!(r#"recurse(people[name = "nobody"], {STEP}).name"#),
            "[]",
        ),
        (
            &format!("people.(recurse(it, {STEP}).name)"),
            r#"[["kid","mum","dad","gran"],["mum","gran","kid","dad"],["dad"],["gran","kid","mum","dad"],["loner"]]"#,
        ),
        (
            r#"recurse("kid", n => flatten(people[name = n].parents))"#,
            r#"["kid","mum","dad","gran"]"#,
        ),
    ]);
}

#[test]
fn steps_over_values_in_their_context() {
    check(&[
        (
            "recurse(1, n => [n * 2, n * 2 + 1], max_depth: 2)",
            "[1,2,3,4,5,6,7]",
        ),
        ("recurse(1, it % 5 + 1)", "[1,2,3,4,5]"),
        ("recurse(xs, it % 3)", "[3,1,2,0]"),
        ("recurse(marks, n => n + 1, max_depth: 1)", "[8,2,9,3]"),
        ("recurse(1, n => marks[0])", "[1]"),
        (
            "customers.(recurse(top, n => n - 1, max_depth: top))",
            "[[2,1,0],[1,0],[1,0]]",
        ),
        (
            "customers.(recurse(orders[0], o => orders[id > o.id]).id)",
            "[[1,2,3],[],[4]]",
        ),
        // A recurse inside a step, reading the outer frontier and a field of
        // the outer row.
        (
            "customers.(recurse(top, n => recurse(n, m => m + top, max_depth: 1), max_depth: 1))",
            "[[2,4],[1,2],[1,2]]",
        ),
        (
            "recurse(1, n => count(recurse(n, m => m + 1, max_depth: 2)) + n, max_depth: 2)",
            "[1,4,7]",
        ),
    ]);
}

#[test]
fn errors() {
    check(&[
        (
            "recurse(1, n => n + 1)",
            "execution error: recurse did not finish: too many levels",
        ),
        (
            "recurse(1, n => n // 0)",
            "execution error: division by zero",
        ),
        (
            r#"recurse(1, n => "a")"#,
            "annotation error: recurse's step gives text, but the elements are int",
        ),
        (
            "recurse(grid, it)",
            "annotation error: recurse starts from a value or a list, not a list of lists",
        ),
        (
            r#"recurse(1, n => n, max_depth: "a")"#,
            "annotation error: 'max_depth:' must be an int",
        ),
        (
            "count(n => 1)",
            "annotation error: 'n =>' takes the place of recurse's step only",
        ),
    ]);
}
