//! The trait, and reading values back: the types are checked once, before any
//! row, and give a [`Plan`] that converts the rows.

use std::collections::{BTreeMap, HashMap};
use std::hash::BuildHasher;

use nql::package::prelude::*;
use nql::types::domain::{convert, is_implicit};
use nql::types::syntax::type_syntax;

use crate::Result;

/// Why a type cannot be read as a Rust type, and where in the result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mismatch {
    /// The field from the result's row, with dots; empty for the row itself.
    pub field: String,
    pub problem: String,
    /// What to write after the refused value, `!::(rust.u64)`, where writing
    /// something makes it fit.
    pub suffix: Option<String>,
    /// The list levels between the field and the refused value.
    pub lists: usize,
}

impl Mismatch {
    /// What to write in place of `expression`, which gives the field: the
    /// suffix after it, for each element where it is a list.
    pub fn rewrite(&self, expression: &str) -> Option<String> {
        let suffix = self.suffix.as_ref()?;
        let mut written = match self.lists {
            0 => format!("{}{suffix}", enclosed(expression)),
            _ => format!("it{suffix}"),
        };
        for level in (0..self.lists).rev() {
            let list = if level == 0 {
                enclosed(expression)
            } else {
                "it".to_string()
            };
            written = format!("{list}.({written})");
        }
        Some(written)
    }
}

/// `expression`, in parentheses unless what is written after it takes all of
/// it: a name, a path, a call, a step.
fn enclosed(expression: &str) -> String {
    let (mut depth, mut quoted, mut escaped, mut whole) = (0usize, false, false, true);
    for c in expression.chars() {
        if quoted {
            quoted = escaped || c != '"';
            escaped = !escaped && c == '\\';
            continue;
        }
        match c {
            '"' => quoted = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            c if depth == 0 => whole &= c.is_alphanumeric() || c == '_' || c == '.',
            _ => {}
        }
    }
    if whole {
        expression.to_string()
    } else {
        format!("({expression})")
    }
}

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = if self.field.is_empty() {
            f.write_str("the result: ")?;
            "it"
        } else {
            write!(f, "field '{}': ", self.field)?;
            &self.field
        };
        f.write_str(&self.problem)?;
        match self.rewrite(name) {
            Some(written) => write!(f, "; write {written}"),
            None => Ok(()),
        }
    }
}

impl std::error::Error for Mismatch {}

impl From<Mismatch> for PackageError {
    fn from(mismatch: Mismatch) -> PackageError {
        PackageError::new(mismatch.to_string())
    }
}

/// What a check of a type gives.
pub type Checked<T> = std::result::Result<T, Mismatch>;

/// A Rust type that NQL has a type for.
///
/// A type that holds itself, as a tree node holds its children, has no NQL
/// type: a struct type cannot contain itself but through a link.
pub trait Nql: Sized + 'static {
    fn nql_type() -> NqlType;

    fn to_value(&self) -> Value;

    /// Checks that a value of `ty`, found at `at`, reads as `Self`, and says
    /// how. A conversion is made only where the domains allow it always.
    fn plan(ty: &NqlType, at: &At) -> Checked<Plan<Self>>;
}

/// How to read the values of one checked type as `T`.
pub struct Plan<T>(Box<dyn Fn(Value) -> Result<T> + Send + Sync>);

impl<T> Plan<T> {
    pub fn new(read: impl Fn(Value) -> Result<T> + Send + Sync + 'static) -> Plan<T> {
        Plan(Box::new(read))
    }

    pub fn read(&self, value: Value) -> Result<T> {
        (self.0)(value)
    }
}

/// How to read a result of `ty` as `T`; an error says which field does not fit
/// and what to write in the query.
pub fn check<T: Nql>(ty: &NqlType) -> Checked<Plan<T>> {
    T::plan(ty, &At::default())
}

/// One value of `ty` as `T`.
pub fn from_value<T: Nql>(ty: &NqlType, value: Value) -> Result<T> {
    check::<T>(ty)?.read(value)
}

/// Where in a result a type is, for messages.
#[derive(Clone, Debug, Default)]
pub struct At {
    /// The fields from the result's row, with dots; empty for the row.
    path: String,
    /// Under an `Option`, so that a cast to write keeps the `?`.
    optional: bool,
    /// The list levels under the field.
    lists: usize,
}

impl At {
    fn field(&self, name: &str) -> At {
        let path = if self.path.is_empty() {
            name.to_string()
        } else {
            format!("{}.{name}", self.path)
        };
        At {
            path,
            optional: false,
            lists: 0,
        }
    }

    pub(crate) fn error(&self, problem: impl std::fmt::Display) -> Mismatch {
        Mismatch {
            field: self.path.clone(),
            problem: problem.to_string(),
            suffix: None,
            lists: self.lists,
        }
    }

    /// `error`, where writing `suffix` after the value answers it.
    fn fixable(&self, problem: impl std::fmt::Display, suffix: String) -> Mismatch {
        let mut mismatch = self.error(problem);
        mismatch.suffix = Some(suffix);
        mismatch
    }

    /// The same place, one list level further in.
    fn element(&self) -> At {
        let mut at = self.clone();
        at.lists += 1;
        at
    }

    /// An error value or a null where neither can be.
    fn unread(&self, value: &Value) -> PackageError {
        let mismatch = match value {
            Value::Error(message) => self.error(message),
            Value::Null => self.error("null"),
            other => self.error(format!("unexpected {other:?}")),
        };
        mismatch.into()
    }
}

/// The check of a scalar Rust type `rust`, whose NQL type is `target`.
pub(crate) fn scalar<T: 'static>(
    ty: &NqlType,
    at: &At,
    rust: &str,
    target: &NqlType,
    extract: fn(Value) -> Option<T>,
) -> Checked<Plan<T>> {
    let Kind::Primitive(to) = &target.kind else {
        panic!("{target:?} is not a primitive");
    };
    let Kind::Primitive(from) = &ty.kind else {
        return Err(at.error(format!("{} is not {rust}", type_syntax(ty))));
    };
    let fits = is_implicit(from.domain(), to.domain());
    let optional = if at.optional { "?" } else { "" };
    if !fits {
        let bang = if ty.optional { "!" } else { "" };
        // Under an `Option`, `ty` is what was inside its `?`.
        let problem = format!("{}{optional} does not fit {rust}", type_syntax(ty));
        let cast = format!("{bang}::({}{optional})", to.qualified_name());
        return Err(at.fixable(problem, cast));
    }
    if ty.optional {
        let problem = format!("{} may be null, and {rust} cannot", type_syntax(ty));
        return Err(at.fixable(problem, "!".to_string()));
    }
    let (from, to, at) = (from.clone(), to.clone(), at.clone());
    Ok(Plan::new(move |value| {
        if matches!(value, Value::Null | Value::Error(_)) {
            return Err(at.unread(&value));
        }
        let converted = convert(&value, from.domain(), to.domain(), to.qualified_name())
            .map_err(|problem| at.error(problem))?;
        extract(converted).ok_or_else(|| at.unread(&value))
    }))
}

/// The check of an enum, read from its variant's name.
pub fn text<T: 'static>(
    ty: &NqlType,
    at: &At,
    rust: &str,
    target: &NqlType,
    variant: fn(&str) -> Option<T>,
) -> Checked<Plan<T>> {
    let name = scalar(ty, at, rust, target, Some)?;
    let (at, rust) = (at.clone(), rust.to_string());
    Ok(Plan::new(move |value| match name.read(value)? {
        Value::Text(text) => variant(&text)
            .ok_or_else(|| at.error(format!("'{text}' is no variant of {rust}")).into()),
        other => Err(at.unread(&other)),
    }))
}

/// A list or struct that is not under an `Option` must be present.
fn present(ty: &NqlType, at: &At, rust: &str) -> Checked<()> {
    if !ty.optional {
        return Ok(());
    }
    let problem = format!("{} may be null, and {rust} cannot", type_syntax(ty));
    Err(at.fixable(problem, "!".to_string()))
}

/// The struct type a derived struct reads.
pub struct Row<'t> {
    record: &'t StructType,
    at: At,
}

impl<'t> Row<'t> {
    pub fn of(ty: &'t NqlType, at: &At, rust: &str) -> Checked<Row<'t>> {
        let Kind::Struct(record) = &ty.kind else {
            return Err(at.error(format!("{} is not {rust}", type_syntax(ty))));
        };
        present(ty, at, rust)?;
        Ok(Row {
            record,
            at: at.clone(),
        })
    }

    /// Where the field `name` is, and how to read it.
    pub fn field<T: Nql>(&self, name: &str) -> Checked<(usize, Plan<T>)> {
        let at = self.at.field(name);
        let index = self
            .record
            .field_index(name)
            .ok_or_else(|| self.at.error(format!("no field '{name}'")))?;
        Ok((index, T::plan(&self.record.fields[index].ty, &at)?))
    }
}

pub fn values(value: Value, at: &At) -> Result<Vec<Value>> {
    match value {
        Value::Struct(values) => Ok(values),
        other => Err(at.unread(&other)),
    }
}

pub fn take(values: &mut [Value], index: usize) -> Value {
    values
        .get_mut(index)
        .map_or(Value::Null, |value| std::mem::replace(value, Value::Null))
}

impl<T: Nql> Nql for Option<T> {
    fn nql_type() -> NqlType {
        optional(T::nql_type())
    }

    fn to_value(&self) -> Value {
        self.as_ref().map_or(Value::Null, T::to_value)
    }

    fn plan(ty: &NqlType, at: &At) -> Checked<Plan<Self>> {
        let present = NqlType {
            kind: ty.kind.clone(),
            optional: false,
        };
        let under = At {
            optional: ty.optional,
            ..at.clone()
        };
        let plan = T::plan(&present, &under)?;
        Ok(Plan::new(move |value| match value {
            Value::Null => Ok(None),
            value => plan.read(value).map(Some),
        }))
    }
}

impl<T: Nql> Nql for Box<T> {
    fn nql_type() -> NqlType {
        T::nql_type()
    }

    fn to_value(&self) -> Value {
        T::to_value(self)
    }

    fn plan(ty: &NqlType, at: &At) -> Checked<Plan<Self>> {
        let plan = T::plan(ty, at)?;
        Ok(Plan::new(move |value| plan.read(value).map(Box::new)))
    }
}

/// The check of a list, read as `C` from its elements.
fn elements<T: Nql, C: FromIterator<T> + 'static>(
    ty: &NqlType,
    at: &At,
    rust: &str,
) -> Checked<Plan<C>> {
    let Kind::List(items) = &ty.kind else {
        return Err(at.error(format!("{} is not {rust}", type_syntax(ty))));
    };
    present(ty, at, rust)?;
    let plan = T::plan(&items.item, &at.element())?;
    let at = at.clone();
    Ok(Plan::new(move |value| match value {
        Value::List(items) => items.into_iter().map(|item| plan.read(item)).collect(),
        other => Err(at.unread(&other)),
    }))
}

impl<T: Nql> Nql for Vec<T> {
    fn nql_type() -> NqlType {
        list(T::nql_type())
    }

    fn to_value(&self) -> Value {
        Value::List(self.iter().map(T::to_value).collect())
    }

    fn plan(ty: &NqlType, at: &At) -> Checked<Plan<Self>> {
        elements::<T, Vec<T>>(ty, at, "a list")
    }
}

/// A map is a list of its entries.
struct Entry<V> {
    key: String,
    value: V,
}

impl<V: Nql> Nql for Entry<V> {
    fn nql_type() -> NqlType {
        crate::types::structure(vec![("key", String::nql_type()), ("value", V::nql_type())])
    }

    fn to_value(&self) -> Value {
        entry(&self.key, &self.value)
    }

    fn plan(ty: &NqlType, at: &At) -> Checked<Plan<Self>> {
        let row = Row::of(ty, at, "a map's entry")?;
        let (key_at, key) = row.field::<String>("key")?;
        let (value_at, value) = row.field::<V>("value")?;
        let at = at.clone();
        Ok(Plan::new(move |row| {
            let mut fields = values(row, &at)?;
            Ok(Entry {
                key: key.read(take(&mut fields, key_at))?,
                value: value.read(take(&mut fields, value_at))?,
            })
        }))
    }
}

fn entry<V: Nql>(key: &str, value: &V) -> Value {
    Value::Struct(vec![Value::Text(key.into()), value.to_value()])
}

/// The check of a map; a key that comes twice is an error.
fn entries<V: Nql, M: Default + 'static>(
    ty: &NqlType,
    at: &At,
    insert: fn(&mut M, String, V) -> bool,
) -> Checked<Plan<M>> {
    let list = elements::<Entry<V>, Vec<Entry<V>>>(ty, at, "a map")?;
    let at = at.clone();
    Ok(Plan::new(move |value| {
        let mut map = M::default();
        for Entry { key, value } in list.read(value)? {
            if !insert(&mut map, key.clone(), value) {
                return Err(at.error(format!("the key '{key}' comes twice")).into());
            }
        }
        Ok(map)
    }))
}

/// Entries are written in the order of their keys.
impl<V: Nql, S: BuildHasher + Default + 'static> Nql for HashMap<String, V, S> {
    fn nql_type() -> NqlType {
        list(Entry::<V>::nql_type())
    }

    fn to_value(&self) -> Value {
        let mut all: Vec<_> = self.iter().collect();
        all.sort_by_key(|(key, _)| *key);
        Value::List(all.into_iter().map(|(k, v)| entry(k, v)).collect())
    }

    fn plan(ty: &NqlType, at: &At) -> Checked<Plan<Self>> {
        entries(ty, at, |map: &mut Self, key, value| {
            map.insert(key, value).is_none()
        })
    }
}

impl<V: Nql> Nql for BTreeMap<String, V> {
    fn nql_type() -> NqlType {
        list(Entry::<V>::nql_type())
    }

    fn to_value(&self) -> Value {
        Value::List(self.iter().map(|(k, v)| entry(k, v)).collect())
    }

    fn plan(ty: &NqlType, at: &At) -> Checked<Plan<Self>> {
        entries(ty, at, |map: &mut Self, key, value| {
            map.insert(key, value).is_none()
        })
    }
}
