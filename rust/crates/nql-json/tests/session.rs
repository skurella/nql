//! JSON through a session: what is read of a file.

use nql::package::Options;
use nql::session::Session;
use nql::types::value::Value;

#[test]
fn a_slice_reads_the_start_of_a_file_of_lines() {
    let path = std::env::temp_dir().join(format!("nql-json-slice-{}.ndjson", std::process::id()));
    // A line far down that does not parse: reading it would fail the query.
    let mut lines: String = (0..10_000).map(|n| format!("{{\"n\": {n}}}\n")).collect();
    lines.push_str("not json\n");
    std::fs::write(&path, lines).unwrap();
    let mut session = Session::new().with(nql_json::package());
    session
        .open_location(None, path.to_str().unwrap(), Options::new())
        .unwrap();
    let prepared = session.prepare("it[:5].(it.n::int)").unwrap();
    let five = Value::List((0..5).map(Value::Int).collect());
    assert_eq!(prepared.run().unwrap(), five);
    let filtered = session.prepare("it[n::int > 2][:2].(it.n::int)").unwrap();
    assert_eq!(
        filtered.run().unwrap(),
        Value::List(vec![Value::Int(3), Value::Int(4)])
    );
    assert!(session.prepare("count(it)").unwrap().run().is_err());
    std::fs::remove_file(path).unwrap();
}
