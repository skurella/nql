//! Reading the catalogs of `rust/corpus/corpus.json`, whose form
//! `python/tools/export_corpus.py`'s docstring describes.
//!
//! The text is one the repository or its tools write, so a text of another
//! form panics.

use std::fmt;

use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value as Json};

use crate::plan::catalog::{SchemaCatalog, TypeCatalog};
use crate::stdlib::types::type_catalog;
use crate::types::alignment::{Alignment, Origin};
use crate::types::nql_type::{FieldDef, Kind, ListType, NqlType, PrimitiveType, StructType};
use crate::types::value::{Scalar, Value};

/// The catalogs of `corpus.json` (the text of the file), each with its name,
/// in the file's order.
pub fn load_catalogs(json: &str) -> Vec<(String, SchemaCatalog)> {
    let UniqueKeys(corpus) = serde_json::from_str(json).expect("corpus.json is JSON");
    // `corpus`, the queries, is not read here.
    let [catalogs, _] = values_of(&corpus, ["catalogs", "corpus"]);
    let catalogs = catalogs.as_object().expect("corpus.json has catalogs");
    catalogs
        .iter()
        .map(|(name, catalog)| (name.clone(), read_catalog(catalog)))
        .collect()
}

/// One catalog, from its JSON text: an object with `alignments` and
/// `entries`, as each of `corpus.json`'s `catalogs` is.
pub fn load_catalog(json: &str) -> SchemaCatalog {
    let UniqueKeys(catalog) = serde_json::from_str(json).expect("a catalog is JSON");
    read_catalog(&catalog)
}

/// A JSON value in which no object repeats a key: `serde_json`'s own `Value`
/// keeps the last of them.
struct UniqueKeys(Json);

impl<'de> Deserialize<'de> for UniqueKeys {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_any(UniqueKeysVisitor)
            .map(UniqueKeys)
    }
}

struct UniqueKeysVisitor;

impl<'de> Visitor<'de> for UniqueKeysVisitor {
    type Value = Json;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_unit<E: Error>(self) -> Result<Json, E> {
        Ok(Json::Null)
    }

    fn visit_bool<E: Error>(self, value: bool) -> Result<Json, E> {
        Ok(value.into())
    }

    fn visit_i64<E: Error>(self, value: i64) -> Result<Json, E> {
        Ok(value.into())
    }

    fn visit_u64<E: Error>(self, value: u64) -> Result<Json, E> {
        Ok(value.into())
    }

    fn visit_f64<E: Error>(self, value: f64) -> Result<Json, E> {
        Ok(value.into())
    }

    fn visit_str<E: Error>(self, value: &str) -> Result<Json, E> {
        Ok(value.into())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Json, A::Error> {
        let mut array = Vec::new();
        while let Some(UniqueKeys(item)) = items.next_element()? {
            array.push(item);
        }
        Ok(Json::Array(array))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Json, A::Error> {
        let mut object = Map::new();
        while let Some((key, UniqueKeys(value))) = entries.next_entry::<String, UniqueKeys>()? {
            if object.contains_key(&key) {
                return Err(A::Error::custom(format!("repeated key '{key}'")));
            }
            object.insert(key, value);
        }
        Ok(Json::Object(object))
    }
}

fn array(json: &Json) -> &[Json] {
    json.as_array()
        .unwrap_or_else(|| panic!("{json} is not a JSON array"))
}

fn text(json: &Json) -> &str {
    json.as_str()
        .unwrap_or_else(|| panic!("{json} is not a JSON string"))
}

/// The values of the object `json`, whose keys are exactly `keys`, in the
/// order of `keys`.
fn values_of<'a, const N: usize>(json: &'a Json, keys: [&str; N]) -> [&'a Json; N] {
    let object = json
        .as_object()
        .unwrap_or_else(|| panic!("{json} is not a JSON object"));
    for key in object.keys() {
        assert!(
            keys.contains(&key.as_str()),
            "unknown key '{key}' in {json}"
        );
    }
    keys.map(|key| {
        object
            .get(key)
            .unwrap_or_else(|| panic!("no key '{key}' in {json}"))
    })
}

/// The catalog's entries, in order.
fn read_catalog(json: &Json) -> SchemaCatalog {
    let [alignment_paths, entries] = values_of(json, ["alignments", "entries"]);

    // One alignment per index, so lists with one index share it.
    let alignments: Vec<Alignment> = array(alignment_paths)
        .iter()
        .map(|path| Alignment::new(Origin::CatalogEntry(text(path).to_string())))
        .collect();

    let mut catalog = SchemaCatalog::new();
    for entry in array(entries) {
        let [name, type_json, value_json] = values_of(entry, ["name", "type", "value"]);
        let name = text(name);
        // Registering a name again would replace the first entry.
        assert!(!catalog.contains(name), "two entries are named '{name}'");
        let nql_type = read_type(type_json, &alignments);
        let value = read_value(value_json, &nql_type);
        catalog.register(name, nql_type, value);
    }
    catalog
}

fn read_type(json: &Json, alignments: &[Alignment]) -> NqlType {
    let [kind_json, optional] = values_of(json, ["kind", "optional"]);
    let optional = optional.as_bool().expect("a type is optional or not");

    // The kind's one key says what it is.
    let kind = kind_json.as_object().expect("a kind is an object");
    let mut keys = kind.iter();
    let (Some((key, content)), None) = (keys.next(), keys.next()) else {
        panic!("a kind has one key: {kind_json}");
    };
    let kind = match key.as_str() {
        "primitive" => Kind::Primitive(read_primitive(text(content))),
        "struct" => {
            let mut fields: Vec<FieldDef> = Vec::new();
            for field in array(content) {
                let [name, field_type] = values_of(field, ["name", "type"]);
                let name = text(name);
                let repeated = fields.iter().any(|field| field.name == name);
                assert!(!repeated, "two fields are named '{name}'");
                fields.push(FieldDef {
                    name: name.to_string(),
                    field_type: read_type(field_type, alignments),
                });
            }
            Kind::Struct(StructType { fields })
        }
        "list" => {
            let [index, item] = values_of(content, ["alignment", "item"]);
            let index = index.as_u64().expect("a list has an alignment's index");
            Kind::List(ListType {
                alignment: alignments[index as usize].clone(),
                item: Box::new(read_type(item, alignments)),
            })
        }
        other => panic!("no kind of type is '{other}'"),
    };
    NqlType { kind, optional }
}

/// `bool`, or a primitive of the default type catalog.
fn read_primitive(name: &str) -> PrimitiveType {
    let types = type_catalog();
    let declared = types.primitives().iter().any(|p| p.name() == name);
    if name != "bool" {
        assert!(declared, "no primitive is named '{name}'");
    }
    PrimitiveType::from_name(name)
}

/// The value `json` holds, read by its type.
fn read_value(json: &Json, nql_type: &NqlType) -> Value {
    if json.is_null() {
        assert!(nql_type.optional, "null for a type that is not optional");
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
        "float" => {
            // An integer would be rounded to a float.
            assert!(
                json.is_f64(),
                "a float is a JSON number with a point: {json}"
            );
            Scalar::Float(json.as_f64().expect("is_f64 was checked"))
        }
        "text" => Scalar::Text(text(json).into()),
        "timestamp" => Scalar::Text(text(json).into()),
        other => panic!("no JSON form for a value of '{other}'"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

        let catalog = one_entry(&kind, "[0.1, 5e-324, 1.7976931348623157e308, -0.0]");

        let expected = [0.1, 5e-324, f64::MAX, -0.0].map(|x| Value::Scalar(Scalar::Float(x)));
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

    const INT: &str = r#"{"kind": {"primitive": "int"}, "optional": false}"#;

    /// Loads a catalog of these entries, with the alignment path `x`.
    fn load_entries(entries: &str) -> SchemaCatalog {
        load_catalog(&format!(
            r#"{{"alignments": ["x"], "entries": [{entries}]}}"#
        ))
    }

    #[test]
    #[should_panic(expected = "null for a type that is not optional")]
    fn null_needs_an_optional_type() {
        one_entry(r#"{"primitive": "int"}"#, "null");
    }

    #[test]
    #[should_panic(expected = "null for a type that is not optional")]
    fn a_null_item_needs_an_optional_item_type() {
        let kind = format!(r#"{{"list": {{"alignment": 0, "item": {INT}}}}}"#);
        one_entry(&kind, "[1, null]");
    }

    #[test]
    #[should_panic(expected = "no key 'value'")]
    fn an_entry_has_a_value() {
        load_entries(&format!(r#"{{"name": "x", "type": {INT}}}"#));
    }

    #[test]
    #[should_panic(expected = "no key 'optional'")]
    fn a_type_says_whether_it_is_optional() {
        load_entries(r#"{"name": "x", "type": {"kind": {"primitive": "int"}}, "value": 1}"#);
    }

    #[test]
    #[should_panic(expected = "unknown key 'extra'")]
    fn a_catalog_has_no_other_keys() {
        load_catalog(r#"{"alignments": [], "entries": [], "extra": 1}"#);
    }

    #[test]
    #[should_panic(expected = "unknown key 'extra'")]
    fn an_entry_has_no_other_keys() {
        load_entries(&format!(
            r#"{{"name": "x", "type": {INT}, "value": 1, "extra": 1}}"#
        ));
    }

    #[test]
    #[should_panic(expected = "unknown key 'extra'")]
    fn a_type_has_no_other_keys() {
        let nql_type = r#"{"kind": {"primitive": "int"}, "optional": false, "extra": 1}"#;
        load_entries(&format!(
            r#"{{"name": "x", "type": {nql_type}, "value": 1}}"#
        ));
    }

    #[test]
    #[should_panic(expected = "a kind has one key")]
    fn a_kind_has_no_other_keys() {
        one_entry(r#"{"primitive": "int", "extra": 1}"#, "1");
    }

    #[test]
    #[should_panic(expected = "unknown key 'extra'")]
    fn a_list_kind_has_no_other_keys() {
        let kind = format!(r#"{{"list": {{"alignment": 0, "item": {INT}, "extra": 1}}}}"#);
        one_entry(&kind, "[]");
    }

    #[test]
    #[should_panic(expected = "unknown key 'extra'")]
    fn a_field_has_no_other_keys() {
        let field = format!(r#"{{"name": "a", "type": {INT}, "extra": 1}}"#);
        one_entry(&format!(r#"{{"struct": [{field}]}}"#), r#"{"a": 1}"#);
    }

    #[test]
    #[should_panic(expected = "two fields are named 'a'")]
    fn a_field_name_is_not_repeated() {
        let field = format!(r#"{{"name": "a", "type": {INT}}}"#);
        let kind = format!(r#"{{"struct": [{field}, {field}]}}"#);
        one_entry(&kind, r#"{"a": 1}"#);
    }

    #[test]
    #[should_panic(expected = "a float is a JSON number with a point")]
    fn a_float_is_not_written_as_an_integer() {
        one_entry(r#"{"primitive": "float"}"#, "3");
    }

    #[test]
    #[should_panic(expected = "no primitive is named 'decimal'")]
    fn a_primitive_is_one_of_the_default_catalogs() {
        // An empty list, so that no value is read by the primitive.
        let item = r#"{"kind": {"primitive": "decimal"}, "optional": false}"#;
        let kind = format!(r#"{{"list": {{"alignment": 0, "item": {item}}}}}"#);
        one_entry(&kind, "[]");
    }

    #[test]
    #[should_panic(expected = "two entries are named 'x'")]
    fn an_entry_name_is_not_repeated() {
        let entry = format!(r#"{{"name": "x", "type": {INT}, "value": 1}}"#);
        load_entries(&format!("{entry}, {entry}"));
    }

    #[test]
    #[should_panic(expected = "unknown key 'extra'")]
    fn the_corpus_has_no_other_keys() {
        load_catalogs(r#"{"catalogs": {}, "corpus": [], "extra": 1}"#);
    }

    #[test]
    #[should_panic(expected = "repeated key 'c'")]
    fn a_catalog_name_is_not_repeated() {
        let catalog = r#"{"alignments": [], "entries": []}"#;
        load_catalogs(&format!(
            r#"{{"catalogs": {{"c": {catalog}, "c": {catalog}}}, "corpus": []}}"#
        ));
    }

    #[test]
    #[should_panic(expected = "repeated key 'corpus'")]
    fn a_top_level_key_is_not_repeated() {
        load_catalogs(r#"{"catalogs": {}, "corpus": [], "corpus": []}"#);
    }

    #[test]
    #[should_panic(expected = "repeated key 'a'")]
    fn a_key_of_a_struct_value_is_not_repeated() {
        one_entry(INT_FIELDS, r#"{"a": 1, "b": null, "a": 2}"#);
    }
}
