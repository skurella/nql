//! Every corpus query, and more that filter and aggregate, gives the same
//! result whatever its sources accept, pushed down or not, whole or batch by
//! batch.

mod support;

use nql::exec::stream::RowBatches;
use nql::exec::{describe_result, format_result_json, Executor};
use nql::optimize::{lifted_out, matches, push_down};
use nql::package::Source;
use nql::plan::builder::{Builder, Built};
use nql::plan::catalog::SchemaCatalog;
use nql::plan::format::{format_lqp_in, TypeFormatter};
use nql::types::element::Kind;
use nql::types::ty::NqlType;
use nql::types::value::Value;
use support::{Log, Rows, MODES};

const CORPUS: &str = include_str!("../../../corpus/corpus.json");

/// Queries that exercise what is pushed down and streamed, per catalog.
const EXTRA: &[(&str, &str)] = &[
    ("university", "sort(students, by: cohort).name"),
    ("university", "sort(students, by: desc(cohort))[:2].name"),
    ("university", "sort(students, by: name)[0]"),
    ("university", "sort(students, by: cohort + 1).name"),
    ("university", "students[cohort > 2023]"),
    ("university", "students[cohort > 2023].{name}"),
    (
        "university",
        "students[cohort = 2023 and name != \"Alice\"].name",
    ),
    (
        "university",
        "students[not (cohort < 2024) or name = \"Alice\"].name",
    ),
    ("university", "students[cohort > 2023][name != \"x\"].name"),
    ("university", "students[cohort > 9999].name"),
    ("university", "students[cohort + 1 > 2023].name"),
    ("university", "count(students)"),
    ("university", "count(students.name)"),
    ("university", "count(students[cohort > 2023])"),
    ("university", "sum(results.grade)"),
    ("university", "sum(results[grade > 1000].grade)"),
    ("university", "min(results.grade)"),
    ("university", "max(results[grade < 0].grade)"),
    ("university", "avg(results.grade)"),
    (
        "university",
        "{n: count(results), s: sum(results.grade), c: students.cohort}",
    ),
    (
        "university",
        "results.{student_name, passed: grade >= grading.pass_mark}",
    ),
    (
        "university",
        "results[grade >= grading.pass_mark].student_name",
    ),
    (
        "university",
        "students.{name, n: count(results[student_name = name])}",
    ),
    ("university", "students.{name, n: count(students)}"),
    (
        "university",
        "courses.{title, n: count(lectures), w: sum(lectures.week)}",
    ),
    ("university", "courses.lectures[week > 1].title"),
    ("university", "flatten(courses.lectures.title)"),
    ("university", "count(flatten(courses.lectures))"),
    (
        "university",
        "group(results, by: {course_title}).{course_title, top: max(value.grade)}",
    ),
    ("university", "results.{student_name} | count(it)"),
    (
        "university",
        "students.{name, c: cohort, both: [cohort, cohort + 1]}",
    ),
    ("university", "students.name[it != \"Alice\"]"),
    ("sample", "customers[country = \"UK\"].name"),
    ("sample", "customers[has_value(phone)].name"),
    ("sample", "customers.{name, n: count(orders)}"),
    (
        "sample",
        "customers.{name, o: orders[status != \"x\"].{status}}",
    ),
    ("sample", "count(customers[id > 1])"),
    ("sample", "sum(flatten(customers.orders.items).quantity)"),
    ("casts", "rows[mark > 1].name"),
    ("casts", "rows[weight > 1].name"),
    ("casts", "avg(rows.mark)"),
    ("casts", "rows.{name, w: weight, m: mark::float}"),
    ("casts", "sum(rows.weight)"),
    ("casts", "rows[mark / 0 > 1].name"),
    ("university", "students[:2]"),
    ("university", "students[1:3].name"),
    ("university", "students[2:1].name"),
    ("university", "students[1:].{name}"),
    ("university", "students[-2:].name"),
    ("university", "students[0].name"),
    ("university", "students[9]"),
    ("university", "students[-1].name"),
    ("university", "students[:0]"),
    ("university", "{a: students[:1].name, b: students[:3].name}"),
    ("university", "students | {a: it[0], b: it[1:3]}"),
    ("university", "students[cohort > 2023][:1].name"),
    ("university", "students[cohort > 2023][1].name"),
    ("university", "count(students[:2])"),
    ("university", "sum(results[1:4].grade)"),
    ("university", "students[:2].{name, n: count(results)}"),
    ("university", "sort(students, by: {cohort, name}).name"),
    (
        "university",
        "sort(students, by: {cohort: desc(cohort)})[:2].name",
    ),
    (
        "university",
        "sort(students, by: {name: desc(name)})[0].name",
    ),
    (
        "university",
        "sort(results, by: {grade})[1:3].{student_name, grade}",
    ),
    (
        "university",
        "sort(results[grade > 50], by: {grade})[:2].grade",
    ),
    ("university", "max(sort(results, by: {grade})[:3].grade)"),
    (
        "university",
        "sort(results, by: {grade})[:3] | {n: count(it), g: it.grade}",
    ),
    ("university", "students.name[:2]"),
    (
        "university",
        "courses.{title, first: lectures[:1].title, second: lectures[1]}",
    ),
    ("university", "courses.lectures[:1].title"),
    ("university", "courses[0].lectures[0].title"),
    ("sample", "customers.{name, o: orders[:1].status}"),
    ("sample", "sort(customers, by: {name})[:2].name"),
    ("casts", "sort(rows, by: {weight})[:2].name"),
    ("casts", "sort(rows, by: {bonus: desc(bonus)}).name"),
    ("casts", "rows[0].name"),
    ("university", "students.{s => n: s.name, g: results[student_name = s.name].grade}"),
    ("university", "results.{r => c: count(students[cohort = r.grade])}"),
    ("university", "students.{name, g: results[student_name = name].grade}"),
    ("university", "students.{name, g: results[name = student_name and grade = 85].grade}"),
    ("university", "courses.{title, r: results[course_title = title and grade = 92]}"),
    ("university", "students.{name, c: courses[staff_name = name].title}"),
    ("university", "results.{s: student_name, c: count(students[name = student_name])}"),
    ("university", "students.{name, n: count(results[student_name = name]), p: results[grade = cohort]}"),
    ("university", "courses.{lectures.{week, same: results[grade = week]}}"),
    ("university", "students.{name, f: results[grade = 85].grade}"),
    ("university", "students.{name, e: results[student_name = name and grade = cohort / 0]}"),
    ("university", "students.{name, e: results[grade / 0 = cohort]}"),
    ("university", "students.{name, g: results[student_name = name][:1].grade}"),
    ("casts", "rows.{name, same: rows[(bonus = mark) ?? false].name}"),
    ("casts", "rows.{name, same: rows[(bonus = bonus) ?? false].name}"),
    ("casts", "rows.{m: mark, same: rows[mark = m].name}"),
    ("casts", "rows.{m: mark, same: rows[weight = m].name}"),
    ("casts", "rows.{m: weight, same: rows[mark = m].name}"),
    ("casts", "rows.{w: weight, same: rows[weight = w].name}"),
    ("casts", "rows.{c: code, same: rows[code = c and mark = 1 / 0].name}"),
    ("casts", "rows[(bonus = 1) ?? false].name"),
    ("casts", "rows[bonus = 1].name"),
    ("casts", "rows[bonus != 1].name"),
    ("casts", "rows[not (bonus = 1)].name"),
    ("casts", "rows[bonus > 0 and mark > 1].name"),
    ("casts", "rows[bonus > 0 or mark > 1].name"),
    ("casts", "count(rows[bonus = 1])"),
    ("casts", "rows[(bonus > 0) ?? true].name"),
    ("casts", "rows[(bonus > 0 and mark > 1) ?? true].name"),
    ("casts", "rows[((bonus > 0) ?? false) or mark > 1].name"),
    ("casts", "rows[(not (bonus = 1)) ?? false].name"),
    ("casts", "count(rows[(bonus = 1) ?? false])"),
    ("university", "group(results, by: {course_title}, into: {n: count(it), s: sum(grade)})"),
    ("university", "group(results, by: {course_title}, into: {a: avg(grade), top: max(grade), n: count(it)}).{course_title, a, top}"),
    ("university", "group(results, by: {student_name}, into: {all: all(it.(grade > 50)), any: any(it.(grade > 90)), low: min(grade)})"),
    ("university", "group(results, by: {course_title}, into: {hi: count(it[grade > 70]), sq: sum(it.(grade * grade))})"),
    ("university", "group(results, by: {course_title}, into: {w: sum(it.(grade + count(course_title)))})"),
    ("university", "group(results[grade > 1000], by: {course_title}, into: {n: count(it)})"),
    ("university", "group(results, by: {}, into: {n: count(it)})"),
    ("university", "sort(group(results, by: {course_title}, into: {n: count(it)}), by: {n: desc(n), course_title})[:2]"),
    ("university", "count(group(results, by: {course_title}, into: {n: count(it)}))"),
    ("university", "group(results, by: {course_title}, into: {names: student_name})"),
    ("university", "sort(results, by: {grade: desc(grade)})[:3].student_name"),
    ("university", "sort(results, by: {course_title, grade})[2:5].{course_title, grade}"),
    ("university", "sort(results, by: {grade})[0]"),
    ("university", "sort(results[grade > 60], by: {grade})[1].grade"),
    ("university", "sort(results, by: {grade: desc(grade / 0)})[:3].grade"),
    ("university", "{n: count(results), a: avg(results.grade), s: sum(results.grade)}"),
    ("university", "count(results) > 3"),
    ("casts", "avg(rows.weight)"),
    ("university", "students.{name, share: cohort / sum(students.cohort)}"),
    ("university", "students.{name, n: count(results), a: avg(results.grade)}"),
    ("university", "students.{name, top: results[grade > 90].student_name}"),
    ("university", "students.{name, mine: results[student_name = name]}"),
    ("casts", "group(rows, by: {code}, into: {w: sum(weight), a: avg(mark)})"),
    ("casts", "group(rows, by: {mark}, into: {bad: sum(it.(1 / (mark - 2)))})"),
];

fn corpus_queries() -> Vec<(String, String)> {
    let corpus: serde_json::Value = serde_json::from_str(CORPUS).unwrap();
    let mut queries = Vec::new();
    for family in corpus["families"].as_array().unwrap() {
        let catalog = family["catalog"].as_str().unwrap();
        for query in family["queries"].as_array().unwrap() {
            queries.push((catalog.to_string(), query.as_str().unwrap().to_string()));
        }
    }
    for (name, pairs) in corpus["equivalences"].as_object().unwrap() {
        let catalog = corpus["equivalence_catalogs"][name].as_str().unwrap();
        for query in pairs
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|pair| pair.as_array().unwrap())
        {
            queries.push((catalog.to_string(), query.as_str().unwrap().to_string()));
        }
    }
    queries.extend(EXTRA.iter().map(|(c, q)| (c.to_string(), q.to_string())));
    queries
}

/// `catalog` with each list read through a test reader.
fn wrapped(catalog: &SchemaCatalog, mode: support::Mode, log: &Log) -> SchemaCatalog {
    let mut wrapped = SchemaCatalog::new();
    for name in catalog.names() {
        let ty: &NqlType = catalog.get_type(name).unwrap();
        let value = catalog.get_value(name).unwrap();
        match (&ty.kind, value) {
            (Kind::List(_), Value::List(rows)) if !ty.optional => {
                let reader = Rows::new(name, ty, rows.clone(), mode, log);
                wrapped.register_source(name, Source::new(ty.clone(), reader));
            }
            _ => wrapped.register(name, ty.clone(), value.clone()),
        }
    }
    wrapped
}

fn build(catalog: &SchemaCatalog, query: &str) -> Option<Built> {
    let ast = nql::syntax::parser::parse(query).ok()?;
    let functions = nql::stdlib::function_catalog();
    let types = nql::stdlib::types::type_catalog();
    Builder::new(catalog, &functions, &types).build(&ast).ok()
}

fn batched(catalog: &SchemaCatalog, built: &Built) -> (&'static str, String, bool) {
    let rows = RowBatches::new(Executor::new(catalog), &built.plan, built.root);
    let streams = rows.streams();
    let mut all = Vec::new();
    for batch in rows {
        match batch {
            Ok(batch) => all.extend(batch),
            Err(error) => return ("execution error", error.0, streams),
        }
    }
    let ty = built.plan.ty(built.root);
    let value = match ty.kind {
        Kind::List(_) => Value::List(all),
        _ => all.pop().expect("one value"),
    };
    ("result", format_result_json(&value, ty), streams)
}

#[test]
fn pushed_down_and_streamed_runs_give_the_whole_result() {
    let catalogs = nql::stdlib::corpus::load_catalogs(CORPUS);
    let (mut compared, mut streamed, mut rewritten, mut looked_up) = (0, 0, 0, 0);
    let mut differences = Vec::new();
    for (name, query) in corpus_queries() {
        let catalog = &catalogs[&name];
        let Some(built) = build(catalog, &query) else {
            continue;
        };
        let expected = describe_result(&built.plan, built.root, catalog);
        for mode in MODES {
            let log = Log::default();
            let sources = wrapped(catalog, mode, &log);
            // As built, pushed down, and as a session runs it: all rewrites.
            for (pushed, rewrites) in [(false, false), (true, false), (true, true)] {
                let mut built = build(&sources, &query).expect("builds as before");
                if rewrites {
                    built.rewrite(lifted_out(&built.plan, built.root));
                }
                if pushed {
                    push_down(&mut built.plan, built.root, &sources);
                }
                if rewrites {
                    built.rewrite(matches(&built.plan, built.root));
                }
                let explain = format_lqp_in(
                    &built.plan,
                    built.root,
                    &mut TypeFormatter::new(),
                    Some(&sources),
                );
                rewritten += usize::from(explain.contains(" ["));
                looked_up += usize::from(explain.contains("lookup "));
                let whole = describe_result(&built.plan, built.root, &sources);
                let (kind, text, streams) = batched(&sources, &built);
                streamed += usize::from(streams);
                compared += 1;
                // Where a run fails, batches may meet another error first.
                // Batches give a list that is null as one of no rows.
                let text = match (expected.1.as_str(), text.as_str()) {
                    ("null", "[]") => "null".to_string(),
                    _ => text,
                };
                let batches_agree = match expected.0 {
                    "result" => (kind, &text) == (expected.0, &expected.1),
                    _ => kind == expected.0,
                };
                if whole != expected || !batches_agree {
                    differences.push(format!(
                        "{query} on {name} {mode:?} pushed={pushed} rewrites={rewrites}\n{explain}\
                         expected {expected:?}\nwhole {whole:?}\nbatches {kind} {text}"
                    ));
                }
            }
        }
    }
    println!(
        "compared {compared}, streamed {streamed}, with a request {rewritten}, \
         looked up {looked_up}"
    );
    assert!(
        differences.is_empty(),
        "{} differ:\n{}",
        differences.len(),
        differences[..differences.len().min(8)].join("\n\n")
    );
    assert!(streamed > 500 && rewritten > 200 && looked_up > 40);
}
