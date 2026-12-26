//! A value a query names, set again between runs of a prepared query.

use std::marker::PhantomData;
use std::sync::{Arc, RwLock};

use nql::package::prelude::*;

use crate::{Nql, Result};

/// ```
/// use nql_rust::{session, Param, SessionExt};
///
/// let mut nql = session();
/// let limit = Param::new(&10u64);
/// nql.bind("limit", &limit);
/// let double = nql.prepare_as::<u64>("limit * 2")?;
/// assert_eq!(double.run()?, 20);
/// limit.set(&50);
/// assert_eq!(double.run()?, 100);
/// # Ok::<(), nql_rust::Error>(())
/// ```
pub struct Param<T> {
    value: Arc<RwLock<Value>>,
    ty: PhantomData<fn() -> T>,
}

impl<T: Nql> Param<T> {
    pub fn new(value: &T) -> Param<T> {
        Param {
            value: Arc::new(RwLock::new(value.to_value())),
            ty: PhantomData,
        }
    }

    /// The value the next runs see.
    pub fn set(&self, value: &T) {
        *self.value.write().expect("a parameter") = value.to_value();
    }
}

impl<T: Nql> From<&Param<T>> for Source {
    fn from(param: &Param<T>) -> Source {
        Source::new(T::nql_type(), Current(param.value.clone()))
    }
}

struct Current(Arc<RwLock<Value>>);

impl Reader for Current {
    fn read(&self, _keys: &[Key], _request: &Request, _run: &Run) -> Result<Batches> {
        Ok(Batches::of_value(
            self.0.read().expect("a parameter").clone(),
        ))
    }

    fn describe(&self, _request: &Request) -> String {
        "a parameter".to_string()
    }
}
