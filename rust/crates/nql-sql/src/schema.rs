//! The relational schema a database package reads, and the names of the links
//! its foreign keys give.

use std::collections::HashSet;
use std::sync::Arc;

use nql::types::ty::NqlType;

#[derive(Clone, Debug, Default)]
pub struct Schema {
    pub tables: Vec<Table>,
}

/// A table or a view.
#[derive(Clone, Debug)]
pub struct Table {
    /// The database's schema that holds it, where it has them.
    pub namespace: Option<String>,
    pub name: String,
    pub view: bool,
    pub columns: Vec<Column>,
    pub primary_key: Vec<String>,
    /// The expressions, quoted, that order the rows where no order is asked
    /// for, and among the rows an order ties: the primary key, or what the
    /// database numbers rows by. None where nothing does, as for a view: then
    /// no read of its rows but a whole one is pushed, as another might give
    /// them in another order.
    pub row_order: Option<Vec<String>>,
    pub foreign_keys: Vec<ForeignKey>,
}

impl Table {
    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|column| column.name == name)
    }
}

/// `columns` of this table equal `referenced` of the table `table`.
#[derive(Clone, Debug)]
pub struct ForeignKey {
    pub columns: Vec<String>,
    pub table: String,
    pub referenced: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Column {
    pub name: String,
    /// The NQL type, optional where the column is nullable.
    pub ty: NqlType,
    pub sql: SqlColumn,
}

/// What the database compares a column as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SqlKind {
    Int {
        min: i64,
        max: i64,
    },
    Float,
    /// The most digits of a value, where the column bounds them; then it
    /// converts to a float.
    Decimal {
        precision: Option<u32>,
    },
    Text,
    /// A type of listed texts, ordered as listed: `equality` and `order` give
    /// its text, and the column itself its order.
    Enum {
        /// As SQL writes the type.
        name: String,
        labels: Arc<[Arc<str>]>,
    },
    Bool,
    Date,
    Timestamp {
        zoned: bool,
    },
    Bytes,
    /// Compared as the text of the named type.
    Opaque(String),
    /// Nothing is pushed: nested values, JSON.
    Other,
}

/// How a column is written in SQL. Each template holds `{}` for the column.
/// None means that the operation is not pushed to the database.
#[derive(Clone, Debug)]
pub struct SqlColumn {
    pub kind: SqlKind,
    /// The expression that reads the value.
    pub select: String,
    /// The operand of `=` and `!=` against a literal.
    pub equality: Option<String>,
    /// The operand of `<`, `order by`, `min`, and of a comparison of two
    /// columns: it states the collation of a text.
    pub order: Option<String>,
    /// The operand that equals a key, and the SQL type of the key.
    pub key: Option<(String, String)>,
    /// Whether `is not null` says what `has_value` does.
    pub null_test: bool,
    /// True of the stored values that are read as error values, and of no
    /// others; None where no stored value is.
    pub wrong: Option<String>,
    /// True of values that are read but compare otherwise in SQL than in NQL:
    /// a filter keeps them for the plan, and nothing is ordered by the column.
    pub differs: Option<String>,
    /// The suffix of the database's `min` and `max` functions that compare as
    /// NQL does, `nql_min_…`; None where its own do.
    pub extreme: Option<String>,
}

impl SqlColumn {
    /// A column that is read as it is, with nothing pushed.
    pub fn read_only() -> SqlColumn {
        SqlColumn {
            kind: SqlKind::Other,
            select: "{}".to_string(),
            equality: None,
            order: None,
            key: None,
            null_test: false,
            wrong: None,
            differs: None,
            extreme: None,
        }
    }

    /// A column every operation is pushed for, on the column itself.
    pub fn plain(kind: SqlKind, key: &str) -> SqlColumn {
        SqlColumn {
            kind,
            select: "{}".to_string(),
            equality: Some("{}".to_string()),
            order: Some("{}".to_string()),
            key: Some(("{}".to_string(), key.to_string())),
            null_test: true,
            wrong: None,
            differs: None,
            extreme: None,
        }
    }
}

/// The name of one link of a foreign key, on the table `table`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkName {
    /// The index of the table that has the link.
    pub table: usize,
    pub name: String,
    /// The indices of the referencing table and of its foreign key.
    pub foreign_key: (usize, usize),
    /// To the one referenced row, or to the many referencing ones.
    pub to_one: bool,
}

/// The links of every foreign key whose referenced table and columns are in
/// the schema, named by these rules:
///
/// - To one, on the referencing table: the column without `_id`
///   (`orders.customer`); for a column without the suffix, or a key of several
///   columns, the referenced table's name.
/// - To many, on the referenced table: the referencing table's name
///   (`customers.orders`). Where a table has several foreign keys to the same
///   table, or the key refers to its own table, `_by_` and the column without
///   `_id` follow (`users.messages_by_sender`,
///   `employees.employees_by_manager`).
/// - A name that a column or an earlier link of the table has gets `_link`,
///   then `_link2`, `_link3`, …. The links to one are named first.
pub fn link_names(schema: &Schema) -> Vec<LinkName> {
    let mut taken: Vec<HashSet<String>> = schema
        .tables
        .iter()
        .map(|table| table.columns.iter().map(|c| c.name.clone()).collect())
        .collect();
    let mut keys = Vec::new();
    for (from, table) in schema.tables.iter().enumerate() {
        for (index, key) in table.foreign_keys.iter().enumerate() {
            let Some(to) = schema.tables.iter().position(|t| t.name == key.table) else {
                continue;
            };
            let own = key.columns.iter().all(|c| table.column(c).is_some());
            let other = key
                .referenced
                .iter()
                .all(|c| schema.tables[to].column(c).is_some());
            if own && other && !key.columns.is_empty() && key.columns.len() == key.referenced.len()
            {
                keys.push((from, index, to));
            }
        }
    }
    let mut names = Vec::new();
    let mut add = |table: usize, wanted: String, foreign_key, to_one| {
        let mut name = wanted.clone();
        let mut number = 1;
        while !taken[table].insert(name.clone()) {
            name = match number {
                1 => format!("{wanted}_link"),
                n => format!("{wanted}_link{n}"),
            };
            number += 1;
        }
        names.push(LinkName {
            table,
            name,
            foreign_key,
            to_one,
        });
    };
    for &(from, index, to) in &keys {
        let key = &schema.tables[from].foreign_keys[index];
        let wanted = match key.columns.as_slice() {
            [column] => stem(column).map(str::to_string),
            _ => None,
        };
        let wanted = wanted.unwrap_or_else(|| schema.tables[to].name.clone());
        add(from, wanted, (from, index), true);
    }
    for &(from, index, to) in &keys {
        let table = &schema.tables[from];
        let same = keys.iter().filter(|k| k.0 == from && k.2 == to).count();
        let mut wanted = table.name.clone();
        if same > 1 || from == to {
            let columns: Vec<&str> = table.foreign_keys[index]
                .columns
                .iter()
                .map(|c| stem(c).unwrap_or(c))
                .collect();
            wanted = format!("{wanted}_by_{}", columns.join("_"));
        }
        add(to, wanted, (from, index), false);
    }
    names
}

/// The column without `_id`, where it has the suffix and more.
fn stem(column: &str) -> Option<&str> {
    column.strip_suffix("_id").filter(|stem| !stem.is_empty())
}
