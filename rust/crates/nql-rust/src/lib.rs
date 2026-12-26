//! Rust values as NQL sources and results, for programs that embed NQL.
//!
//! ```
//! use nql_rust::{collect, rows, Nql};
//!
//! #[derive(Nql, Debug, PartialEq)]
//! struct Order {
//!     id: u64,
//!     #[nql(rename = "total")]
//!     cents: i64,
//!     note: Option<String>,
//! }
//!
//! let orders = [Order { id: 1, cents: 250, note: None }];
//! let source = rows(&orders).source();
//! assert_eq!(collect::<Order>(&source).unwrap(), orders);
//!
//! // Reading checks the types before any row: a narrowing is never implicit.
//! #[derive(Nql, Debug)]
//! struct Small {
//!     total: u32,
//! }
//! assert_eq!(
//!     collect::<Small>(&source).unwrap_err().0,
//!     "field 'total': rust.i64 does not fit u32; write total::(rust.u32)",
//! );
//! ```

// So that the derive's `::nql_rust` paths work in this crate too.
extern crate self as nql_rust;

mod plan;
mod source;
mod types;
mod writer;

use nql::package::prelude::{Manifest, Package};
use nql::types::element::{Kind, PrimitiveType};

pub use nql::package::{PackageError, Result};
pub use nql::types::ty::NqlType;
pub use nql::types::value::Value;
pub use nql_rust_derive::Nql;

pub use plan::{check, from_value, At, Nql, Plan};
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
