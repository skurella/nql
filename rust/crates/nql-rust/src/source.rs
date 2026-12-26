//! Rust values as sources, with links between them.

use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::Arc;

use nql::package::prelude::*;
use nql::package::BATCH_ROWS;

use crate::plan::{check, Nql, Plan};
use crate::Result;

/// A list of `T`s as a source. Where `T` is a struct, links can be added to its
/// rows, at any time before the query is planned.
pub struct Rows<T> {
    source: Source,
    record: Option<Record>,
    row: PhantomData<fn() -> T>,
}

/// Copies of `items`, converted now.
pub fn rows<T: Nql>(items: &[T]) -> Rows<T> {
    let values: Vec<Value> = items.iter().map(T::to_value).collect();
    make(values.len(), move |i| values[i].clone())
}

/// `items`, each converted as a query reads it.
pub fn rows_owned<T: Nql + Send + Sync>(items: impl Into<Arc<Vec<T>>>) -> Rows<T> {
    let items = items.into();
    make(items.len(), move |i| items[i].to_value())
}

/// One value, read as it is: `item` itself, not a list of it.
pub fn value<T: Nql>(item: &T) -> Source {
    Source::value(T::nql_type(), item.to_value())
}

/// Every row of a source as `T`; the type is checked first.
pub fn collect<T: Nql>(source: &Source) -> Result<Vec<T>> {
    let row = match &source.ty.kind {
        Kind::List(items) => &*items.item,
        _ => &source.ty,
    };
    let plan: Plan<T> = check(row)?;
    let batches = source
        .reader
        .read(&[Vec::new()], &Request::default(), &Run::new())?;
    let mut all = Vec::new();
    for batch in batches {
        for row in batch?.into_rows() {
            all.push(plan.read(row)?);
        }
    }
    Ok(all)
}

type Get = Arc<dyn Fn(usize) -> Value + Send + Sync>;

fn make<T: Nql>(len: usize, get: impl Fn(usize) -> Value + Send + Sync + 'static) -> Rows<T> {
    let ty = T::nql_type();
    let record = ty.kind.as_struct().filter(|_| !ty.optional).map(|fields| {
        let name = std::any::type_name::<T>();
        let name = name.rsplit("::").next().unwrap_or(name);
        record(name, fields.fields.clone())
    });
    let names = ty.kind.as_struct().map_or(Vec::new(), |s| {
        s.fields.iter().map(|f| f.name.clone()).collect()
    });
    let row = record.as_ref().map_or(ty, Record::ty);
    let reader = Memory {
        len,
        get: Arc::new(get),
        names,
    };
    Rows {
        source: Source::new(list(row), reader),
        record,
        row: PhantomData,
    }
}

impl<T: Nql> Rows<T> {
    pub fn source(&self) -> Source {
        self.source.clone()
    }

    /// The type of a row.
    pub fn row_type(&self) -> NqlType {
        self.record.as_ref().map_or_else(T::nql_type, Record::ty)
    }

    fn record(&self) -> &Record {
        self.record
            .as_ref()
            .expect("only the rows of a struct have links")
    }

    /// A field `name` that lists the rows of `other` whose fields `to` equal
    /// these rows' fields `own`, for each `(own, to)` of `on`.
    pub fn relate_many<U: Nql>(&self, name: &str, other: &Rows<U>, on: &[(&str, &str)]) {
        let ty = list(other.row_type());
        self.record().relate(name, ty, &other.source, on);
    }

    /// As [`Rows::relate_many`], where there is at most one such row.
    pub fn relate_one<U: Nql>(&self, name: &str, other: &Rows<U>, on: &[(&str, &str)]) {
        let ty = optional(other.row_type());
        self.record().relate(name, ty, &other.source, on);
    }

    /// A field `name` computed by `find`: it is given the keys of some rows,
    /// all distinct, and gives the list of each, in the same order.
    ///
    /// A key is the value of the field `on` names, or, where `K` is a struct,
    /// the fields of `on` by their names.
    ///
    /// ```
    /// # use nql_rust::{rows, Nql};
    /// #[derive(Nql)]
    /// struct Customer {
    ///     id: u64,
    /// }
    /// let customers = rows(&[Customer { id: 2 }]);
    /// customers
    ///     .link_many("squares", &["id"], |ids: &[u64]| {
    ///         ids.iter().map(|id| vec![id * id]).collect()
    ///     })
    ///     .unwrap();
    /// ```
    pub fn link_many<K: Nql, R: Nql>(
        &self,
        name: &str,
        on: &[&str],
        find: impl Fn(&[K]) -> Vec<Vec<R>> + Send + Sync + 'static,
    ) -> Result<()> {
        let reader = self.computed(name, on, move |keys: &[K]| {
            let found = find(keys).into_iter();
            found
                .map(|rows| rows.iter().map(R::to_value).collect())
                .collect()
        })?;
        self.record().link(name, list(R::nql_type()), on, reader);
        Ok(())
    }

    /// As [`Rows::link_many`], for a field with at most one value.
    pub fn link_one<K: Nql, R: Nql>(
        &self,
        name: &str,
        on: &[&str],
        find: impl Fn(&[K]) -> Vec<Option<R>> + Send + Sync + 'static,
    ) -> Result<()> {
        let reader = self.computed(name, on, move |keys: &[K]| {
            let found = find(keys).into_iter();
            found
                .map(|row| row.iter().map(R::to_value).collect())
                .collect()
        })?;
        self.record()
            .link(name, optional(R::nql_type()), on, reader);
        Ok(())
    }

    /// Checks that the fields `on` read as `K`.
    fn computed<K: Nql>(
        &self,
        name: &str,
        on: &[&str],
        find: impl Fn(&[K]) -> Vec<Vec<Value>> + Send + Sync + 'static,
    ) -> Result<impl Reader> {
        let record = self.record().ty();
        let record = record.kind.as_struct().expect("a record");
        let mut fields = Vec::new();
        for own in on {
            let found = record
                .field(own)
                .ok_or_else(|| PackageError::new(format!("link '{name}': no field '{own}'")))?;
            // A key holds no null.
            let ty = NqlType {
                kind: found.ty.kind.clone(),
                optional: false,
            };
            fields.push(field(own, ty));
        }
        let whole = K::nql_type().kind.as_struct().is_some();
        let ty = match (whole, fields.as_slice()) {
            (true, _) => NqlType::structure(fields, false),
            (false, [one]) => one.ty.clone(),
            (false, _) => {
                return Err(PackageError::new(format!(
                    "link '{name}': a key of {} fields is read into a struct",
                    on.len()
                )))
            }
        };
        let plan =
            check::<K>(&ty).map_err(|e| PackageError::from(e).while_(format!("link '{name}'")))?;
        Ok(Computed {
            name: name.to_string(),
            whole,
            plan,
            find,
        })
    }
}

impl<T> From<&Rows<T>> for Source {
    fn from(rows: &Rows<T>) -> Source {
        rows.source.clone()
    }
}

impl<T> From<Rows<T>> for Source {
    fn from(rows: Rows<T>) -> Source {
        rows.source
    }
}

struct Memory {
    len: usize,
    get: Get,
    /// The fields of a row, which a relation reads by.
    names: Vec<String>,
}

/// Equal keys give equal text, whichever way a number is held.
fn key_text<'v>(values: impl Iterator<Item = &'v Value>) -> String {
    values
        .map(|value| match value {
            Value::Int(n) => format!("{n};"),
            Value::Decimal(d) => format!("{};", d.normalized()),
            Value::Float(x) => format!("{x};"),
            other => format!("{other:?};"),
        })
        .collect()
}

impl Reader for Memory {
    fn read(&self, keys: &[Key], request: &Request, run: &Run) -> Result<Batches> {
        let (get, run, len) = (self.get.clone(), run.clone(), self.len);
        if request.by.is_empty() {
            let mut next = 0;
            return Ok(Batches::new(std::iter::from_fn(move || {
                if next == len {
                    return None;
                }
                if run.is_cancelled() {
                    next = len;
                    return Some(Err(PackageError::cancelled()));
                }
                let end = len.min(next + BATCH_ROWS);
                let batch = (next..end).map(|i| get(i)).collect();
                next = end;
                Some(Ok(Batch::of_rows(batch)))
            })));
        }
        let mut places = Vec::new();
        for by in &request.by {
            let place = self.names.iter().position(|n| n == by);
            places.push(place.ok_or_else(|| PackageError::new(format!("no field '{by}'")))?);
        }
        let wanted: HashMap<String, usize> = keys
            .iter()
            .enumerate()
            .map(|(i, key)| (key_text(key.iter()), i))
            .collect();
        let found = (0..len).filter_map(move |i| {
            let row = get(i);
            let Value::Struct(values) = &row else {
                return None;
            };
            let key = wanted.get(&key_text(places.iter().map(|&p| &values[p])))?;
            Some((*key, row))
        });
        Ok(Batches::keyed(found.collect::<Vec<_>>()))
    }

    fn describe(&self, _request: &Request) -> String {
        format!("{} Rust values", self.len)
    }
}

struct Computed<K, F> {
    name: String,
    /// The key is read as one struct, not as its one value.
    whole: bool,
    plan: Plan<K>,
    find: F,
}

impl<K, F> Reader for Computed<K, F>
where
    F: Fn(&[K]) -> Vec<Vec<Value>> + Send + Sync,
{
    fn read(&self, keys: &[Key], _request: &Request, _run: &Run) -> Result<Batches> {
        let mut read = Vec::with_capacity(keys.len());
        for key in keys {
            let value = match key.as_slice() {
                [one] if !self.whole => one.clone(),
                fields => Value::Struct(fields.to_vec()),
            };
            read.push(self.plan.read(value)?);
        }
        let found = (self.find)(&read);
        if found.len() != keys.len() {
            return Err(PackageError::new(format!(
                "link '{}': {} results for {} keys",
                self.name,
                found.len(),
                keys.len()
            )));
        }
        let rows = found
            .into_iter()
            .enumerate()
            .flat_map(|(key, rows)| rows.into_iter().map(move |row| (key, row)));
        Ok(Batches::keyed(rows.collect::<Vec<_>>()))
    }

    fn describe(&self, _request: &Request) -> String {
        format!("Rust function '{}'", self.name)
    }
}
