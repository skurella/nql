// Append to crates/nql/src/exec/tests.rs.
#[cfg(test)]
mod diff_tmp {
    use super::*;
    use serde_json::Value as J;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    fn val(j: &J) -> Value {
        if j.is_null() {
            return null();
        }
        let (k, v) = j.as_object().unwrap().iter().next().unwrap();
        match k.as_str() {
            "i" => int(v.as_i64().unwrap()),
            "f" => float(f64::from_bits(v.as_str().unwrap().parse().unwrap())),
            "s" => text(v.as_str().unwrap()),
            "b" => Scalar::Bool(v.as_bool().unwrap()).into(),
            "e" => error_value(v.as_str().unwrap()),
            "l" => list(v.as_array().unwrap().iter().map(val).collect()),
            _ => strukt(v.as_array().unwrap().iter().map(val).collect()),
        }
    }

    fn run(op: &str, p: &[J], a: &[Value]) -> Value {
        let u = |i: usize| p[i].as_u64().unwrap() as usize;
        match op {
            "project" => project(&a[0], &a[1], u(0)),
            "lift" => lift(&a[0], &a[1], u(0), u(1)),
            "filter" => filter(&a[0], &a[1], u(0)),
            "group" => {
                let kept: Vec<usize> =
                    p[1].as_array().unwrap().iter().map(|x| x.as_u64().unwrap() as usize).collect();
                group::group_by(&a[0], &a[1], &kept, u(0))
            }
            "flatten" => flatten(&a[0], u(0), u(1)),
            "field" => field_access(&a[0], u(1), u(0)),
            "coalesce" => apply_per_row(u(0), &[&a[0], &a[1]], &mut |row| coalesce(row[0], row[1])),
            "present2" => apply_per_present_row(u(0), &[&a[0], &a[1]], &mut |row| {
                Value::List(row.iter().map(|&v| v.clone()).collect())
            }),
            "has" => apply_per_row(u(0), &[&a[0]], &mut |row| has_value(row[0])),
            "assert" => apply_per_row(u(0), &[&a[0]], &mut |row| assert_present(row[0])),
            "struct" => {
                let cols: Vec<&Value> = a.iter().collect();
                apply_per_row(u(0), &cols, &mut |row| {
                    Value::Struct(row.iter().map(|&value| value.clone()).collect())
                })
            }
            "listlit" => {
                let cols: Vec<&Value> = a.iter().collect();
                apply_per_row(u(0), &cols, &mut |row| {
                    Value::List(row.iter().map(|&value| value.clone()).collect())
                })
            }
            "agg" => {
                let takes_error_elements = p[1].as_bool().unwrap();
                apply_per_present_row(u(0), &[&a[0]], &mut |row| {
                    let elements = list_of(row[0]);
                    let error = (!takes_error_elements).then(|| error_among(elements));
                    match error.flatten() {
                        Some(error) => Value::Error(error.clone()),
                        None => Value::List(elements.into()),
                    }
                })
            }
            other => panic!("{other}"),
        }
    }

    #[test]
    #[ignore]
    fn diff() {
        std::panic::set_hook(Box::new(|_| {}));
        let lines = std::fs::read_to_string(std::env::var("CASES").unwrap()).unwrap();
        let (mut n, mut bad) = (0, 0);
        let mut by_op = std::collections::BTreeMap::<String, usize>::new();
        for line in lines.lines() {
            let case: J = serde_json::from_str(line).unwrap();
            let op = case["op"].as_str().unwrap();
            let args: Vec<Value> = case["a"].as_array().unwrap().iter().map(val).collect();
            let got = catch_unwind(AssertUnwindSafe(|| run(op, case["p"].as_array().unwrap(), &args)));
            let same = match (&got, case.get("panic")) {
                (Err(_), Some(_)) => true,
                (Ok(value), None) => {
                    *value == val(&case["r"])
                        && value.first_error().map(|e| e.message.to_string())
                            == case["fe"].as_str().map(str::to_string)
                }
                _ => false,
            };
            n += 1;
            if !same {
                bad += 1;
                *by_op.entry(op.to_string()).or_default() += 1;
                if by_op[op] <= 3 {
                    eprintln!("DIFF {line}\n  rust: {:?}", got.as_ref().ok());
                }
            }
        }
        eprintln!("{n} cases, {bad} differ: {by_op:?}");
        assert_eq!(bad, 0);
    }
}
