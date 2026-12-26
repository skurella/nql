mod common;

use common::check;

#[test]
fn indexes() {
    check(&[
        ("xs[0]", "3"),
        ("xs[-1]", "1"),
        ("xs[10]", "null"),
        ("xs[-10]", "null"),
        ("none[0]", "null"),
        ("xs[1 + 1]", "2"),
        ("marks[0]", "null"),
        ("marks[1]", "8"),
        ("grid[1]", "[]"),
        ("grid[5]", "null"),
        ("grid[0][0]", "3"),
        ("grid.(it[0])", "[3,null,2]"),
        ("customers[0].name", r#""Ada""#),
        ("customers.orders[0].id", "[1,null,4]"),
        ("customers.(orders[top - 1]).id", "[2,null,4]"),
        ("people.parents[0]", r#"["mum","gran",null,"kid",null]"#),
        (
            "customers.(sort(orders, by: {total})[0].total)",
            "[10,null,20]",
        ),
        // An int that reads the element is a predicate.
        ("xs[it]", "annotation error: filter predicate must be bool"),
        ("xs[1 // 0]", "execution error: division by zero"),
    ]);
}

#[test]
fn slices() {
    check(&[
        ("xs[1:]", "[1,2,1]"),
        ("xs[:2]", "[3,1]"),
        ("xs[1:3]", "[1,2]"),
        ("xs[-2:]", "[2,1]"),
        ("xs[:-1]", "[3,1,2]"),
        ("xs[3:1]", "[]"),
        ("xs[:]", "[3,1,2,1]"),
        ("none[:2]", "[]"),
        ("grid[1:]", "[[],[2]]"),
        ("grid.(it[:1])", "[[3],[],[2]]"),
        ("customers.orders[:1].id", "[[1],[],[4]]"),
        ("customers.(orders[1:].id)", "[[2,3],[],[]]"),
        ("customers.(orders[:top].id)", "[[1,2],[],[4]]"),
        ("xs[:marks[0]]", "null"),
        // A slice is a new list: it does not pair with the one it came from.
        ("count(customers.(orders[:2]).(it))", "3"),
        (
            r#"xs[:"a"]"#,
            "annotation error: a slice bound must be an int",
        ),
        (
            "5[:1]",
            "annotation error: a slice requires a list, but what it follows is a single value",
        ),
    ]);
}
