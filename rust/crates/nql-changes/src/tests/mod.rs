//! The codec on random values and changes, the format by example, and logs
//! written and read back.

mod codec;
mod logs;
mod research;
mod writers;

use std::path::PathBuf;
use std::sync::Arc;

use nql::package::prelude::*;
use nql::types::value::Object;

/// An empty directory of this test's own.
pub(crate) fn directory(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nql-changes-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub(crate) fn object(pairs: &[(&str, Value)]) -> Value {
    let pairs = pairs.iter().map(|(key, value)| (*key, value.clone()));
    Value::Object(Arc::new(Object::from_pairs(pairs)))
}
