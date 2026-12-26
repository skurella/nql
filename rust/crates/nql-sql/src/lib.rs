//! What SQL sources share: a relational schema as an NQL source, a `Request`
//! as SQL, and values as JSON for the writers.
//!
//! A database is one struct whose tables are links with an empty key. A
//! foreign key gives a link to one row on the referencing table and a link to
//! many on the referenced one; a join table needs nothing more.

mod json;
mod query;
mod reader;
mod replica;
mod schema;
mod write;

pub use json::{json_text, json_value};
pub use query::{located, Dialect, Parameter, Statement};
pub use reader::{database, Connection, Rows};
pub use replica::{
    changed_rows, fenced, key_values, Found, Kept, KeptTable, Row, Store, TableReplica, Update,
    Writes, ID, POSITIONS,
};
pub use schema::{link_names, Column, ForeignKey, LinkName, Schema, SqlColumn, SqlKind, Table};
pub use write::{Mode, ResultShape};

/// A name as a quoted SQL identifier.
pub fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}
