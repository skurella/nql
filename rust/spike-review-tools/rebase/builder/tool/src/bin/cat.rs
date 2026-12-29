//! cat: each malformed catalog text, and whether `load_catalog` accepts it.
use nql::stdlib::corpus::{load_catalog, load_catalogs};
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let int = r#"{"kind": {"primitive": "int"}, "optional": false}"#;
    let cases: Vec<(&str, String)> = vec![
        ("struct type with two fields named a (empty list, so no value read)", format!(r#"{{"alignments": ["x"], "entries": [{{"name": "x", "type": {{"kind": {{"list": {{"alignment": 0, "item": {{"kind": {{"struct": [{{"name": "a", "type": {int}}}, {{"name": "a", "type": {int}}}]}}, "optional": false}}}}}}, "optional": false}}, "value": []}}]}}"#)),
        ("duplicate JSON key optional (false then true), value null", format!(r#"{{"alignments": [], "entries": [{{"name": "x", "type": {{"kind": {{"primitive": "int"}}, "optional": false, "optional": true}}, "value": null}}]}}"#)),
        ("duplicate key name in an entry", format!(r#"{{"alignments": [], "entries": [{{"name": "x", "name": "y", "type": {int}, "value": 1}}]}}"#)),
        ("alignment path never used", format!(r#"{{"alignments": ["x", "unused"], "entries": [{{"name": "x", "type": {int}, "value": 1}}]}}"#)),
        ("alignment path not a string's entry (path names no entry)", format!(r#"{{"alignments": ["nope.q"], "entries": [{{"name": "x", "type": {{"kind": {{"list": {{"alignment": 0, "item": {int}}}}}, "optional": false}}, "value": [1]}}]}}"#)),
        ("two alignments with one path", format!(r#"{{"alignments": ["x", "x"], "entries": [{{"name": "x", "type": {{"kind": {{"list": {{"alignment": 0, "item": {{"kind": {{"list": {{"alignment": 1, "item": {int}}}}}, "optional": false}}}}}}, "optional": false}}, "value": [[1]]}}]}}"#)),
        ("one alignment for both levels of a nested list", format!(r#"{{"alignments": ["x"], "entries": [{{"name": "x", "type": {{"kind": {{"list": {{"alignment": 0, "item": {{"kind": {{"list": {{"alignment": 0, "item": {int}}}}}, "optional": false}}}}}}, "optional": false}}, "value": [[1]]}}]}}"#)),
        ("entry named like a type (int)", format!(r#"{{"alignments": [], "entries": [{{"name": "int", "type": {int}, "value": 1}}]}}"#)),
        ("entry named it", format!(r#"{{"alignments": [], "entries": [{{"name": "it", "type": {int}, "value": 1}}]}}"#)),
        ("entry with an empty name", format!(r#"{{"alignments": [], "entries": [{{"name": "", "type": {int}, "value": 1}}]}}"#)),
        ("field with an empty name", format!(r#"{{"alignments": [], "entries": [{{"name": "x", "type": {{"kind": {{"struct": [{{"name": "", "type": {int}}}]}}, "optional": false}}, "value": {{"": 1}}}}]}}"#)),
        ("timestamp that is no timestamp", r#"{"alignments": [], "entries": [{"name": "x", "type": {"kind": {"primitive": "timestamp"}, "optional": false}, "value": "not a time"}]}"#.to_string()),
        ("primitive type (a type value) with a text", r#"{"alignments": [], "entries": [{"name": "x", "type": {"kind": {"primitive": "type"}, "optional": false}, "value": "int"}]}"#.to_string()),
        ("int as 1.0", format!(r#"{{"alignments": [], "entries": [{{"name": "x", "type": {int}, "value": 1.0}}]}}"#)),
        ("float as 1e2", r#"{"alignments": [], "entries": [{"name": "x", "type": {"kind": {"primitive": "float"}, "optional": false}, "value": 1e2}]}"#.to_string()),
        ("struct value with keys in another order", format!(r#"{{"alignments": [], "entries": [{{"name": "x", "type": {{"kind": {{"struct": [{{"name": "a", "type": {int}}}, {{"name": "b", "type": {int}}}]}}, "optional": false}}, "value": {{"b": 1, "a": 2}}}}]}}"#)),
        ("struct value with a repeated key", format!(r#"{{"alignments": [], "entries": [{{"name": "x", "type": {{"kind": {{"struct": [{{"name": "a", "type": {int}}}]}}, "optional": false}}, "value": {{"a": 1, "a": 2}}}}]}}"#)),
        ("alignment index 0.0", format!(r#"{{"alignments": ["x"], "entries": [{{"name": "x", "type": {{"kind": {{"list": {{"alignment": 0.0, "item": {int}}}}}, "optional": false}}, "value": [1]}}]}}"#)),
        ("alignment index out of range", format!(r#"{{"alignments": ["x"], "entries": [{{"name": "x", "type": {{"kind": {{"list": {{"alignment": 7, "item": {int}}}}}, "optional": false}}, "value": [1]}}]}}"#)),
    ];
    for (what, text) in cases {
        let r = std::panic::catch_unwind(|| load_catalog(&text));
        println!("{:8} {what}", if r.is_ok() { "ACCEPTED" } else { "rejected" });
    }
    let top = r#"{"catalogs": {"a": {"alignments": [], "entries": []}, "a": {"alignments": [], "entries": []}}, "extra": 1}"#;
    let r = std::panic::catch_unwind(|| load_catalogs(top).len());
    println!("{:?} corpus with a repeated catalog name and an unknown top-level key", r.ok());
}
