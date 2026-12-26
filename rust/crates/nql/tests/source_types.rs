//! A type that comes with a source, as a database's enum, is named as
//! `package.name`, and prints as a query writes it.

use nql::exec::format_result_json;
use nql::package::prelude::*;
use nql::session::Session;

/// A package whose sources bring `mood` and `point(x)`, and which declares
/// `pair(n)`, read from its text.
struct Db;

fn of(name: &str, domain: Domain, storage: Storage) -> PrimitiveType {
    PrimitiveType::of_package("db", name, domain, storage)
}

fn mood(labels: &[&str]) -> PrimitiveType {
    let labels: Vec<std::sync::Arc<str>> = labels.iter().map(|l| (*l).into()).collect();
    of("mood", Domain::OneOf(labels.into()), Storage::Utf8)
}

fn pair(n: &str) -> PrimitiveType {
    of(
        &format!("pair({n})"),
        Domain::int64(),
        Storage::Int { bytes: 8 },
    )
}

impl Package for Db {
    fn manifest(&self) -> Manifest {
        Manifest::new("db", "a database")
    }

    fn type_named(&self, text: &str) -> Option<PrimitiveType> {
        let n = text.strip_prefix("pair(")?.strip_suffix(')')?;
        Some(pair(n))
    }

    fn source_types(&self) -> Option<&str> {
        Some("open the database")
    }

    fn open(&self, _options: Options, _context: &Context) -> Result<Source> {
        Err(PackageError::new("not opened here"))
    }
}

fn source(ty: PrimitiveType) -> Source {
    let row = record("row", vec![field("m", primitive(&ty))]);
    let rows = vec![Value::Struct(vec![Value::Text("sad".into())])];
    Source::value(list(row.ty()), Value::List(rows))
}

fn run(session: &Session, query: &str) -> String {
    let prepared = match session.prepare(query) {
        Ok(prepared) => prepared,
        Err(error) => return format!("error: {}", error.message),
    };
    let value = prepared.run().expect("the query runs");
    let text = format_result_json(&value, prepared.ty());
    text.lines().map(str::trim_start).collect()
}

#[test]
fn a_type_a_source_brings_is_named_and_prints_as_written() {
    let mut session = Session::new().with(Db);
    assert_eq!(
        run(&session, "\"sad\"::(db.mood)"),
        "error: no type 'mood' in package 'db'; open the database"
    );
    session.bind("a", source(mood(&["sad", "happy"])));
    assert_eq!(run(&session, "\"happy\"::(db.mood)"), "\"happy\"");
    let parsed = session.parse_type("list(struct(m: db.mood))").unwrap();
    assert_eq!(
        nql::types::syntax::cast_target_syntax(&parsed),
        "list(struct(m: db.mood))"
    );
    // The same type from another source is no other one.
    session.bind("b", source(mood(&["sad", "happy"])));
    assert_eq!(run(&session, "\"happy\"::(db.mood)"), "\"happy\"");
    // A different one of the name is not chosen between.
    session.bind("b", source(mood(&["sad"])));
    let error = "db.mood is a different type in 'a' and in 'b'";
    assert_eq!(
        run(&session, "\"happy\"::(db.mood)"),
        format!("error: {error}")
    );
    assert_eq!(session.parse_type("db.mood").unwrap_err().message, error);
    // A source bound again brings its new types only.
    session.bind("a", source(mood(&["sad"])));
    assert_eq!(run(&session, "\"sad\"::(db.mood)"), "\"sad\"");
}

#[test]
fn a_name_that_is_no_bare_word_is_written_in_backticks() {
    let mut session = Session::new().with(Db);
    // Read from its text by the package, with no source that has it.
    assert_eq!(run(&session, "3::(db.`pair(2)`)"), "3");
    let spaced = of("my mood", Domain::text(), Storage::Utf8);
    session.bind("a", source(spaced.clone()));
    assert_eq!(spaced.qualified_name(), "db.`my mood`");
    assert_eq!(spaced.name(), "my mood");
    for written in ["db.`my mood`", "db.`pair(2)`", "db.pair(2)"] {
        let ty = session.parse_type(&format!("list({written}?)")).unwrap();
        let shown = nql::types::syntax::type_syntax(&ty);
        let again = session.parse_type(&shown).unwrap();
        assert_eq!(nql::types::syntax::type_syntax(&again), shown);
        assert!(
            run(&session, &format!("\"1\"::?({written})")) != "error",
            "{written}"
        );
    }
    // In the value of a type, and in an error, as a query writes it.
    assert_eq!(run(&session, "a[0].m::(db.`my mood`)"), "\"sad\"");
    let error = run(&session, "a[0].m + 1");
    assert!(error.contains("db.`my mood`"), "{error}");
}
