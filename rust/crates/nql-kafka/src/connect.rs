//! The encodings Kafka Connect and Debezium use by default for dates, times
//! and decimals, where a message carries its schema: written again as text
//! that a typed field reads.

use std::sync::Arc;

use nql::package::prelude::*;
use nql::types::time::{format_date, Timestamp};
use nql::types::value::Object;
use nql_json::{to_json, Decoder, Style};

/// The payload of a message whose schema names such encodings; None for any
/// other message.
pub(crate) fn decoded(bytes: &[u8]) -> Option<Vec<u8>> {
    let has = |what: &[u8]| bytes.windows(what.len()).any(|w| w == what);
    let encoded = has(b"io.debezium.") || has(b"org.apache.kafka.connect.data.");
    if !encoded || !has(b"\"schema\"") {
        return None;
    }
    let dynamic = primitive(&PrimitiveType::new("dynamic"));
    let message = Decoder::default().decode(bytes, &dynamic, "message").ok()?;
    let Value::Object(message) = message else {
        return None;
    };
    let payload = plain(message.get("schema")?, message.get("payload")?);
    Some(to_json(&dynamic, &payload, Style::Compact).into_bytes())
}

/// `value`, which `schema` describes, with what is encoded written as text.
fn plain(schema: &Value, value: &Value) -> Value {
    let Value::Object(schema) = schema else {
        return value.clone();
    };
    let name = match schema.get("name") {
        Some(Value::Text(name)) => &**name,
        _ => "",
    };
    encoded(name, schema, value).unwrap_or_else(|| inside(schema, value))
}

/// The elements of an array and the values of a map, by the schema of each,
/// and the fields of a struct.
fn inside(schema: &Object, value: &Value) -> Value {
    match (schema.get("items"), schema.get("values"), value) {
        (Some(items), _, Value::List(found)) => {
            Value::List(found.iter().map(|one| plain(items, one)).collect())
        }
        (_, Some(values), Value::Object(object)) => {
            let entries = object
                .iter()
                .map(|(key, one)| (Arc::<str>::from(key), plain(values, one)));
            Value::Object(Arc::new(Object::from_pairs(entries)))
        }
        // A map whose keys are no texts is a list of pairs.
        (_, Some(values), Value::List(pairs)) => {
            let pair = |pair: &Value| match pair {
                Value::List(pair) if pair.len() == 2 => {
                    let key = schema.get("keys").map(|keys| plain(keys, &pair[0]));
                    let key = key.unwrap_or_else(|| pair[0].clone());
                    Value::List(vec![key, plain(values, &pair[1])])
                }
                other => other.clone(),
            };
            Value::List(pairs.iter().map(pair).collect())
        }
        _ => fields(schema, value),
    }
}

/// The fields of a struct, each by its own schema.
fn fields(schema: &Object, value: &Value) -> Value {
    let (Some(Value::List(fields)), Value::Object(object)) = (schema.get("fields"), value) else {
        return value.clone();
    };
    let schema_of = |key: &str| {
        fields.iter().find(|field| match field {
            Value::Object(field) => {
                matches!(field.get("field"), Some(Value::Text(f)) if &**f == key)
            }
            _ => false,
        })
    };
    let entries = object.iter().map(|(key, value)| {
        let value = match schema_of(key) {
            Some(schema) => plain(schema, value),
            None => value.clone(),
        };
        (Arc::<str>::from(key), value)
    });
    Value::Object(Arc::new(Object::from_pairs(entries)))
}

fn encoded(name: &str, schema: &Object, value: &Value) -> Option<Value> {
    let time = |per_second: i64| {
        let Value::Int(n) = value else {
            return None;
        };
        let nanos = n.rem_euclid(per_second) * (1_000_000_000 / per_second);
        let time = Timestamp::new(n.div_euclid(per_second), u32::try_from(nanos).ok()?)?;
        Some(Value::Text(time.format(false).into()))
    };
    // A time of day, from a count of `per_second` since midnight.
    let clock = |per_second: i64| {
        let Value::Int(n) = value else {
            return None;
        };
        let seconds = n.div_euclid(per_second);
        let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
        let mut text = format!("{hour:02}:{minute:02}:{second:02}");
        let fraction = n.rem_euclid(per_second);
        if fraction != 0 {
            let digits = per_second.ilog10() as usize;
            let fraction = format!("{fraction:0digits$}");
            text.push('.');
            text.push_str(fraction.trim_end_matches('0'));
        }
        Some(Value::Text(text.into()))
    };
    match name {
        "io.debezium.time.Time" | "org.apache.kafka.connect.data.Time" => clock(1_000),
        "io.debezium.time.MicroTime" => clock(1_000_000),
        "io.debezium.time.NanoTime" => clock(1_000_000_000),
        "io.debezium.time.Date" | "org.apache.kafka.connect.data.Date" => match value {
            Value::Int(days) => Some(Value::Text(format_date(i32::try_from(*days).ok()?).into())),
            _ => None,
        },
        "io.debezium.time.Timestamp" | "org.apache.kafka.connect.data.Timestamp" => time(1_000),
        "io.debezium.time.MicroTimestamp" => time(1_000_000),
        "io.debezium.time.NanoTimestamp" => time(1_000_000_000),
        "org.apache.kafka.connect.data.Decimal" => {
            let Some(Value::Object(parameters)) = schema.get("parameters") else {
                return None;
            };
            let Some(Value::Text(scale)) = parameters.get("scale") else {
                return None;
            };
            decimal(value, scale.parse().ok()?)
        }
        "io.debezium.data.VariableScaleDecimal" => {
            let Value::Object(value) = value else {
                return None;
            };
            let Some(Value::Int(scale)) = value.get("scale") else {
                return None;
            };
            decimal(value.get("value")?, u32::try_from(*scale).ok()?)
        }
        _ => None,
    }
}

/// An unscaled integer, big-endian and in base64, with `scale` digits after
/// the point.
fn decimal(value: &Value, scale: u32) -> Option<Value> {
    let Value::Text(text) = value else {
        return None;
    };
    let bytes = base64(text)?;
    if bytes.is_empty() || bytes.len() > 16 || scale > 38 {
        return None;
    }
    let negative = bytes[0] & 0x80 != 0;
    let mut wide = [if negative { 0xFF } else { 0 }; 16];
    wide[16 - bytes.len()..].copy_from_slice(&bytes);
    let unscaled = i128::from_be_bytes(wide);
    let scale = scale as usize;
    let digits = format!("{:0>1$}", unscaled.unsigned_abs(), scale + 1);
    let (whole, fraction) = digits.split_at(digits.len() - scale);
    let sign = if negative { "-" } else { "" };
    let point = if scale == 0 { "" } else { "." };
    Some(Value::Text(
        format!("{sign}{whole}{point}{fraction}").into(),
    ))
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let (mut out, mut held, mut bits) = (Vec::new(), 0u32, 0);
    for byte in text.bytes().take_while(|b| *b != b'=') {
        let six = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        held = held << 6 | u32::from(six);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(message: &str) -> String {
        String::from_utf8(decoded(message.as_bytes()).expect("encoded")).unwrap()
    }

    #[test]
    fn values_of_maps_and_times_of_day() {
        let date = r#"{"type":"int32","name":"io.debezium.time.Date"}"#;
        let time = r#"{"type":"int64","name":"io.debezium.time.MicroTime","field":"at"}"#;
        let map = format!(r#"{{"type":"map","values":{date},"field":"days"}}"#);
        let pairs = format!(r#"{{"type":"map","keys":{date},"values":{date},"field":"by"}}"#);
        let message = format!(
            r#"{{"schema":{{"type":"struct","fields":[{time},{map},{pairs}]}},
                "payload":{{"at":3723500000,"days":{{"a":1}},"by":[[0,1]]}}}}"#
        );
        assert_eq!(
            written(&message),
            r#"{"at":"01:02:03.5","days":{"a":"1970-01-02"},"by":[["1970-01-01","1970-01-02"]]}"#
        );
    }
}
