//! NQL over your own Rust values: bind them, query them, get Rust values back.
//!
//! ```
//! use nql_rust::{rows, session, Nql, SessionExt};
//!
//! #[derive(Nql)]
//! struct Order {
//!     customer: String,
//!     total: u64,
//! }
//!
//! #[derive(Nql, Debug, PartialEq)]
//! struct Spent {
//!     customer: String,
//!     total: u64,
//! }
//!
//! let orders = [
//!     Order { customer: "ann".into(), total: 70 },
//!     Order { customer: "bo".into(), total: 5 },
//!     Order { customer: "ann".into(), total: 40 },
//! ];
//!
//! let mut nql = session();
//! nql.bind("orders", rows(&orders));
//! let spent: Vec<Spent> =
//!     nql.query("group(orders, by: {customer}).{customer, total: sum(value.total)}")?;
//!
//! assert_eq!(spent[0], Spent { customer: "ann".into(), total: 110 });
//! assert_eq!(nql.query_one::<i64>("count(orders)")?, 3);
//! # Ok::<(), nql_rust::Error>(())
//! ```
//!
//! # Parameters
//!
//! A query names a single value as it names a list:
//!
//! ```
//! # use nql_rust::{rows, session, value, SessionExt};
//! let mut nql = session();
//! nql.bind("totals", rows(&[70u64, 5, 40]));
//! nql.bind("min_total", value(&40u64));
//! assert_eq!(nql.query::<u64>("totals[it >= min_total]")?, [70, 40]);
//! # Ok::<(), nql_rust::Error>(())
//! ```
//!
//! [`rows`] copies a slice, [`rows_owned`] takes a vector, and a [`Param`] can
//! be set again between the runs of a [`Query`].
//!
//! # Types are checked before any row is read
//!
//! A conversion that could lose something is written in the query, not made
//! silently:
//!
//! ```
//! # use nql_rust::{rows, session, Decimal, Nql, SessionExt};
//! #[derive(Nql)]
//! struct Order {
//!     total: Decimal, // as a database's `numeric`
//! }
//!
//! #[derive(Nql, Debug)]
//! struct Charge {
//!     total: u64,
//! }
//!
//! let mut nql = session();
//! nql.bind("orders", rows(&[Order { total: "12".parse().unwrap() }]));
//!
//! let refused = nql.query::<Charge>("orders.{total}").unwrap_err();
//! assert_eq!(
//!     refused.to_string(),
//!     "field 'total': decimal does not fit u64; write total::(rust.u64)\n\n\
//!      1 | orders.{total}\n  |         ^^^^^",
//! );
//! let charges: Vec<Charge> = nql.query("orders.{total::(rust.u64)}")?;
//! assert_eq!(charges[0].total, 12);
//! # Ok::<(), nql_rust::Error>(())
//! ```
//!
//! # Links
//!
//! Rows are linked by their fields ([`Rows::relate_many`]) or by a function
//! ([`Rows::link_many`]). See `examples/orders.rs`, and `examples/etl.rs` for a
//! query written to a file.

#[cfg(doctest)]
#[doc = include_str!("../../../guide/tutorials/embed.md")]
pub struct EmbedTutorial;

#[cfg(doctest)]
#[doc = include_str!("../../../guide/docs/rust.md")]
pub struct RustGuide;

#[cfg(doctest)]
#[doc = include_str!("../../../guide/docs/types.md")]
pub struct TypesGuide;

// So that the derive's `::nql_rust` paths work in this crate too.
extern crate self as nql_rust;

mod param;
mod plan;
mod query;
mod source;
mod types;
mod writer;

use nql::package::prelude::{Manifest, Package};
use nql::types::element::{Kind, PrimitiveType};

pub use nql::package::{PackageError, Result};
pub use nql::session::{ErrorKind, Session};
pub use nql::types::decimal::Decimal;
pub use nql::types::ty::NqlType;
pub use nql::types::value::Value;
pub use nql_rust_derive::Nql;

pub use param::Param;
pub use plan::{check, from_value, At, Checked, Mismatch, Nql, Plan};
pub use query::{query, query_one, session, Error, Query, SessionExt};
pub use source::{collect, rows, rows_owned, value, Rows};
pub use types::{Bytes, INTEGERS};
pub use writer::VecWriter;

/// What the derive's code calls.
#[doc(hidden)]
pub mod __private {
    pub use crate::plan::{take, text, values, Row};
    pub use crate::types::{enumeration, structure};
}

pub fn package() -> Rust {
    Rust::default()
}

/// The `rust` package: the types a query can name. Its sources are made in
/// code, with [`rows`], so it opens none from options.
#[derive(Default)]
pub struct Rust {
    enums: Vec<PrimitiveType>,
}

impl Rust {
    /// Declares the enum `T`, so that a query can write `x::(rust.Name)`.
    pub fn with_enum<T: Nql>(mut self) -> Rust {
        if let Kind::Primitive(primitive) = T::nql_type().kind {
            self.enums.push(primitive);
        }
        self
    }
}

impl Package for Rust {
    fn manifest(&self) -> Manifest {
        let mut manifest = Manifest::new("rust", "values of the program that runs the query");
        manifest.reads = false;
        manifest
    }

    fn types(&self) -> Vec<PrimitiveType> {
        let mut types = types::all();
        types.extend(self.enums.iter().cloned());
        types
    }
}
