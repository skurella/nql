//! Reading the catalogs of `rust/corpus/corpus.json`, whose form
//! `python/tools/export_corpus.py`'s docstring describes.
//!
//! The text is one the repository or its tools write, so a text of another
//! form panics.

use serde_json::Value as Json;

use crate::plan::catalog::SchemaCatalog;
use crate::types::alignment::{Alignment, Origin};
use crate::types::nql_type::{FieldDef, Kind, ListType, NqlType, PrimitiveType, StructType};
use crate::types::value::{Scalar, Value};

/// The catalogs of `corpus.json` (the text of the file), each with its name,
/// in the file's order.
pub fn load_catalogs(json: &str) -> Vec<(String, SchemaCatalog)> {
    let corpus: Json = serde_json::from_str(json).expect("corpus.json is JSON");
    let catalogs = corpus["catalogs"]
        .as_object()
        .expect("corpus.json has catalogs");
    catalogs
        .iter()
        .map(|(name, catalog)| (name.clone(), read_catalog(catalog)))
        .collect()
}

/// One catalog, from its JSON text: an object with `alignments` and
/// `entries`, as each of `corpus.json`'s `catalogs` is.
pub fn load_catalog(json: &str) -> SchemaCatalog {
    let catalog: Json = serde_json::from_str(json).expect("a catalog is JSON");
    read_catalog(&catalog)
}

fn array(json: &Json) -> &[Json] {
    json.as_array()
        .unwrap_or_else(|| panic!("{json} is not a JSON array"))
}

fn text(json: &Json) -> &str {
    json.as_str()
        .unwrap_or_else(|| panic!("{json} is not a JSON string"))
}

/// The catalog's entries, in order.
fn read_catalog(json: &Json) -> SchemaCatalog {
    // One alignment per index, so lists with one index share it.
    let alignments: Vec<Alignment> = array(&json["alignments"])
        .iter()
        .map(|path| Alignment::new(Origin::CatalogEntry(text(path).to_string())))
        .collect();

    let mut catalog = SchemaCatalog::new();
    for entry in array(&json["entries"]) {
        let nql_type = read_type(&entry["type"], &alignments);
        let value = read_value(&entry["value"], &nql_type);
        catalog.register(text(&entry["name"]), nql_type, value);
    }
    catalog
}

fn read_type(json: &Json, alignments: &[Alignment]) -> NqlType {
    let optional = json["optional"]
        .as_bool()
        .expect("a type is optional or not");

    // The kind's one key says what it is.
    let kind = json["kind"].as_object().expect("a kind is an object");
    let mut keys = kind.iter();
    let (Some((key, content)), None) = (keys.next(), keys.next()) else {
        panic!("a kind has one key: {}", json["kind"]);
    };
    let kind = match key.as_str() {
        "primitive" => Kind::Primitive(PrimitiveType::from_name(text(content))),
        "struct" => {
            let fields = array(content).iter().map(|field| FieldDef {
                name: text(&field["name"]).to_string(),
                field_type: read_type(&field["type"], alignments),
            });
            Kind::Struct(StructType {
                fields: fields.collect(),
            })
        }
        "list" => {
            let index = content["alignment"]
                .as_u64()
                .expect("a list has an alignment's index");
            Kind::List(ListType {
                alignment: alignments[index as usize].clone(),
                item: Box::new(read_type(&content["item"], alignments)),
            })
        }
        other => panic!("no kind of type is '{other}'"),
    };
    NqlType { kind, optional }
}

/// The value `json` holds, read by its type.
fn read_value(json: &Json, nql_type: &NqlType) -> Value {
    if json.is_null() {
        return Value::Null;
    }
    match &nql_type.kind {
        Kind::List(list) => Value::List(
            array(json)
                .iter()
                .map(|item| read_value(item, &list.item))
                .collect(),
        ),
        Kind::Struct(struct_type) => {
            let object = json.as_object().expect("a struct is a JSON object");
            // A struct value holds no names, so they are checked here.
            let names = struct_type.fields.iter().map(|field| &field.name);
            assert!(
                object.keys().eq(names),
                "the keys of {json} are not the fields of its type"
            );
            Value::Struct(
                struct_type
                    .fields
                    .iter()
                    .zip(object.values())
                    .map(|(field, value)| read_value(value, &field.field_type))
                    .collect(),
            )
        }
        Kind::Primitive(primitive) => Value::Scalar(read_scalar(json, primitive)),
    }
}

fn read_scalar(json: &Json, primitive: &PrimitiveType) -> Scalar {
    match primitive.name() {
        "bool" => Scalar::Bool(json.as_bool().expect("a bool is a JSON boolean")),
        "int" => Scalar::Int(json.as_i64().expect("an int is a JSON integer of 64 bits")),
        "float" => Scalar::Float(json.as_f64().expect("a float is a JSON number")),
        "text" => Scalar::Text(text(json).into()),
        "timestamp" => Scalar::Text(text(json).into()),
        other => panic!("no JSON form for a value of '{other}'"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::catalog::TypeCatalog;
    use crate::stdlib::types::type_catalog;
    use crate::types::value::conforms;

    const CORPUS: &str = include_str!("../../../../corpus/corpus.json");

    fn catalog_named<'a>(catalogs: &'a [(String, SchemaCatalog)], name: &str) -> &'a SchemaCatalog {
        let mut named = catalogs.iter();
        &named.find(|(n, _)| n == name).unwrap().1
    }

    #[test]
    fn every_corpus_value_conforms_to_its_type() {
        let types = type_catalog();
        let catalogs = load_catalogs(CORPUS);

        let names: Vec<&str> = catalogs.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["university", "optional", "casts", "sample"]);
        for (catalog_name, catalog) in &catalogs {
            assert!(!catalog.names().is_empty());
            for name in catalog.names() {
                let nql_type = catalog.get_type(name).unwrap();
                let value = catalog.get_value(name).unwrap();

                let checked = conforms(value, nql_type, &|p| types.representation(p));

                assert_eq!(checked, Ok(()), "{catalog_name}.{name}");
            }
        }
    }

    #[test]
    fn corpus_entries_keep_their_order_and_values() {
        let catalogs = load_catalogs(CORPUS);
        let casts = catalog_named(&catalogs, "casts");
        let optional = catalog_named(&catalogs, "optional");

        assert_eq!(
            casts.names(),
            ["rows", "big", "zs", "zn", "ys", "xss", "posts", "visits"]
        );
        // 2^53 + 1, which no float holds.
        assert_eq!(
            casts.get_value("big"),
            Some(&Value::Scalar(Scalar::Int(9007199254740993)))
        );
        assert_eq!(optional.get_value("mark"), Some(&Value::Null));
    }

    /// A catalog with the alignment paths `rows`, `rows` and `other`, and an
    /// int list per `(name, index)`.
    fn int_lists(entries: &[(&str, usize)]) -> String {
        let entries: Vec<String> = entries
            .iter()
            .map(|(name, index)| {
                let item = r#"{"kind": {"primitive": "int"}, "optional": false}"#;
                let kind = format!(r#"{{"list": {{"alignment": {index}, "item": {item}}}}}"#);
                let nql_type = format!(r#"{{"kind": {kind}, "optional": false}}"#);
                format!(r#"{{"name": "{name}", "type": {nql_type}, "value": [1]}}"#)
            })
            .collect();
        format!(
            r#"{{"alignments": ["rows", "rows", "other"], "entries": [{}]}}"#,
            entries.join(",")
        )
    }

    #[test]
    fn lists_share_an_alignment_exactly_when_they_have_its_index() {
        let json = int_lists(&[("a", 0), ("b", 0), ("c", 1), ("d", 2)]);
        let alignment = |catalog: &SchemaCatalog, name: &str| {
            let axes = catalog.get_type(name).unwrap().cardinality();
            axes[0].alignment.clone()
        };
        let path = |path: &str| Origin::CatalogEntry(path.to_string());

        let catalog = load_catalog(&json);
        let again = load_catalog(&json);

        let [a, b, c, d] = ["a", "b", "c", "d"].map(|name| alignment(&catalog, name));
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, d);
        assert_eq!(a.origin(), &path("rows"));
        assert_eq!(c.origin(), &path("rows"));
        assert_eq!(d.origin(), &path("other"));
        // Another load makes new alignments.
        assert_ne!(alignment(&again, "a"), a);
    }

    /// A catalog of one entry `x` of the type with the kind `kind`.
    fn one_entry(kind: &str, value: &str) -> SchemaCatalog {
        let nql_type = format!(r#"{{"kind": {kind}, "optional": false}}"#);
        let entry = format!(r#"{{"name": "x", "type": {nql_type}, "value": {value}}}"#);
        load_catalog(&format!(r#"{{"alignments": ["x"], "entries": [{entry}]}}"#))
    }

    const INT_FIELDS: &str = r#"{"struct": [
        {"name": "a", "type": {"kind": {"primitive": "int"}, "optional": false}},
        {"name": "b", "type": {"kind": {"primitive": "int"}, "optional": true}}]}"#;

    #[test]
    fn floats_are_read_exactly() {
        let item = r#"{"kind": {"primitive": "float"}, "optional": false}"#;
        let kind = format!(r#"{{"list": {{"alignment": 0, "item": {item}}}}}"#);

        let catalog = one_entry(&kind, "[0.1, 5e-324, 1.7976931348623157e308, -0.0, 3]");

        let expected = [0.1, 5e-324, f64::MAX, -0.0, 3.0].map(|x| Value::Scalar(Scalar::Float(x)));
        assert_eq!(catalog.get_value("x"), Some(&Value::List(expected.into())));
    }

    #[test]
    fn a_struct_holds_its_fields_values_in_order() {
        let catalog = one_entry(INT_FIELDS, r#"{"a": 1, "b": null}"#);

        let expected = [Value::Scalar(Scalar::Int(1)), Value::Null];
        assert_eq!(
            catalog.get_value("x"),
            Some(&Value::Struct(expected.into()))
        );
    }

    #[test]
    #[should_panic(expected = "are not the fields of its type")]
    fn a_struct_has_the_names_of_its_fields() {
        one_entry(INT_FIELDS, r#"{"a": 1, "c": 2}"#);
    }

    #[test]
    #[should_panic(expected = "are not the fields of its type")]
    fn a_struct_has_every_field() {
        one_entry(INT_FIELDS, r#"{"a": 1}"#);
    }
}
