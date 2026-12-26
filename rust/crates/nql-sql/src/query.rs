//! A `Request` as SQL.
//!
//! A request is taken `Exactly` when the SQL gives what NQL would give on the
//! rows in memory. Where a stored value can be an error value (a NaN decimal,
//! a text in an integer column of SQLite):
//!
//! - a filter also keeps every row that has one, so that the plan, filtering
//!   again, sees the error: `AtLeast`, and nothing may follow the filter;
//! - an aggregate also asks whether there was one, and gives the error:
//!   `Exactly`;
//! - an order by such a value is refused.

use std::fmt::Write;
use std::sync::Arc;

use nql::package::{Accept, Aggregation, Direction, Request, RowExpr};
use nql::types::decimal::Decimal;
use nql::types::domain::{text_form, Domain};
use nql::types::element::PrimitiveType;
use nql::types::time::Timestamp;
use nql::types::ty::NqlType;
use nql::types::value::Value;

use crate::quote;
use crate::schema::{Column, SqlKind, Table};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    Sqlite,
    Postgres,
}

/// The most parameters one SQLite statement is given.
const SQLITE_PARAMETERS: usize = 30_000;

#[derive(Clone, Debug, PartialEq)]
pub enum Parameter {
    /// One value. For Postgres it is null or the text of a value.
    One(Value),
    /// A Postgres `text[]`.
    Many(Vec<String>),
}

#[derive(Clone, Debug)]
pub struct Statement {
    pub sql: String,
    pub parameters: Vec<Parameter>,
    /// The type each column of the result is decoded as.
    pub columns: Vec<NqlType>,
}

/// An expression of a request in SQL.
struct Sql {
    kind: SqlKind,
    /// The operand of `=`; the whole expression for a computed value.
    equality: Option<String>,
    /// The operand of `<` and of `order by`, in the value's own order.
    order: Option<String>,
    /// The operand of a text function, and of a comparison with a text.
    text: Option<String>,
    /// The texts that a literal is one of.
    listed: Option<Arc<[Arc<str>]>>,
    nullable: bool,
    null_test: bool,
    literal: Option<Value>,
    /// Conditions of which one is true where a stored value it reads is an
    /// error value.
    wrong: Vec<String>,
    /// Conditions of which one is true where a stored value it reads compares
    /// otherwise in SQL.
    differs: Vec<String>,
    /// The suffix of the `min` and `max` that compare as NQL does.
    extreme: Option<String>,
}

impl Sql {
    /// Whether this is a literal that is null or one of its type's texts.
    fn labelled(&self) -> bool {
        match (&self.literal, &self.listed) {
            (Some(Value::Null), _) => true,
            (Some(Value::Text(text)), Some(labels)) => labels.contains(text),
            _ => false,
        }
    }

    fn computed(sql: String, kind: SqlKind, nullable: bool, wrong: Vec<String>) -> Sql {
        Sql {
            kind,
            equality: Some(sql.clone()),
            order: Some(sql.clone()),
            text: Some(sql),
            listed: None,
            nullable,
            null_test: true,
            literal: None,
            wrong,
            differs: Vec::new(),
            extreme: None,
        }
    }
}

struct Builder<'a> {
    table: &'a Table,
    dialect: Dialect,
    parameters: Vec<Parameter>,
}

/// How an aggregate is made of the columns the database gives.
enum Fold {
    Count,
    /// An integer sum: the text of it (Postgres), or the sums of the high and
    /// the low halves of the values (SQLite, whose `sum` fails on overflow).
    SumInt,
    SumDecimal,
    /// `min` or `max`.
    Extreme,
    /// Of integers: the exact sum and the count.
    Average,
    /// `any` (true) or `all` (false): the value that decides it.
    Deciding(bool),
}

struct Folded {
    fold: Fold,
    /// The result columns it is made of.
    width: usize,
    /// Where one more column says that some value was an error value, what
    /// the aggregate's error then says.
    wrong: Option<String>,
    ty: PrimitiveType,
    name: String,
}

pub(crate) struct Query<'a> {
    table: &'a Table,
    request: &'a Request,
    dialect: Dialect,
    accept: Accept,
}

/// What `request` is in SQL, or None where the database is not to do it.
pub(crate) fn compile<'a>(
    table: &'a Table,
    request: &'a Request,
    dialect: Dialect,
) -> Option<Query<'a>> {
    let mut query = Query {
        table,
        request,
        dialect,
        accept: Accept::Exactly,
    };
    query.build(&[])?;
    let may_be_wrong = {
        let mut builder = Builder::new(table, dialect);
        let mut found = false;
        for condition in &request.filter {
            let sql = builder.expression(condition)?;
            found |= !sql.wrong.is_empty() || !sql.differs.is_empty();
        }
        found
    };
    if may_be_wrong {
        let followed =
            !request.order.is_empty() || request.limit.is_some() || request.aggregate.is_some();
        if followed {
            return None;
        }
        query.accept = Accept::AtLeast;
    }
    Some(query)
}

impl Query<'_> {
    pub(crate) fn accept(&self) -> Accept {
        self.accept
    }

    /// The SQL, on one line, as for one key.
    pub(crate) fn describe(&self) -> String {
        let key = vec![Value::Null; self.request.by.len()];
        let keys: Vec<(usize, &Vec<Value>)> = if key.is_empty() {
            Vec::new()
        } else {
            vec![(0, &key)]
        };
        let (statement, _) = self.build(&keys).expect("compiled before");
        statement.sql
    }

    /// The statements that read the rows of `keys`.
    pub(crate) fn statements(&self, keys: &[Vec<Value>]) -> Vec<Statement> {
        if self.request.by.is_empty() {
            return vec![self.build(&[]).expect("compiled before").0];
        }
        // A key no value of the column can equal has no rows.
        let keys: Vec<(usize, &Vec<Value>)> = keys
            .iter()
            .enumerate()
            .filter(|(_, key)| self.can_equal(key))
            .collect();
        let size = match self.dialect {
            Dialect::Postgres => usize::MAX,
            Dialect::Sqlite => {
                let used = self.build(&[]).expect("compiled before").0.parameters.len();
                (SQLITE_PARAMETERS - used) / self.request.by.len()
            }
        };
        keys.chunks(size.min(keys.len().max(1)))
            .map(|chunk| self.build(chunk).expect("compiled before").0)
            .collect()
    }

    /// For each column of the table that a read of rows selects, where it is.
    pub(crate) fn shape(&self) -> Vec<Option<String>> {
        let columns = self.table.columns.iter();
        columns
            .map(|c| self.request.uses(&c.name).then(|| self.place(c)))
            .collect()
    }

    /// `table.column`, as a message names it.
    fn place(&self, column: &Column) -> String {
        format!("{}.{}", self.table.name, column.name)
    }

    /// One row of a statement's result, as the request gives it, with the
    /// index of its key.
    pub(crate) fn row(&self, row: Vec<Value>) -> (usize, Value) {
        let mut values = row.into_iter();
        let mut key = 0;
        if !self.request.by.is_empty() {
            match values.next() {
                Some(Value::Int(index)) => key = index as usize,
                other => panic!("{other:?} is not a key's index"),
            }
        }
        let Some(aggregates) = &self.request.aggregate else {
            let fields = self
                .table
                .columns
                .iter()
                .map(|column| match self.request.uses(&column.name) {
                    true => located(values.next().expect("a column"), &|| self.place(column)),
                    false => Value::Null,
                })
                .collect();
            return (key, Value::Struct(fields));
        };
        let folded = self.folds(aggregates);
        let fields = folded
            .iter()
            .map(|fold| {
                let parts: Vec<Value> = values.by_ref().take(fold.width).collect();
                let wrong = fold.wrong.is_some()
                    && matches!(values.next(), Some(Value::Bool(true) | Value::Int(1)));
                let value = fold.value(parts);
                // A deciding element decides even beside an error value.
                let decided = matches!(fold.fold, Fold::Deciding(d) if value == Value::Bool(d));
                match &fold.wrong {
                    Some(message) if wrong && !decided => Value::Error(message.as_str().into()),
                    _ => value,
                }
            })
            .collect();
        (key, Value::Struct(fields))
    }

    fn folds(&self, aggregates: &[Aggregation]) -> Vec<Folded> {
        aggregates
            .iter()
            .map(|aggregate| {
                let wrong = aggregate.operand.as_ref().and_then(|operand| {
                    let fields = operand.fields().into_iter();
                    let mut columns = fields.filter_map(|name| self.table.column(name));
                    let column = columns.find(|c| c.sql.wrong.is_some())?;
                    let place = self.place(column);
                    let ty = column.ty.kind.as_primitive()?.name();
                    Some(format!("{place}: a value is not a {ty}"))
                });
                let fold = match &*aggregate.function {
                    "count" => Fold::Count,
                    "sum" if matches!(aggregate.ty.domain(), Domain::Decimal { .. }) => {
                        Fold::SumDecimal
                    }
                    "sum" => Fold::SumInt,
                    "avg" => Fold::Average,
                    "any" => Fold::Deciding(true),
                    "all" => Fold::Deciding(false),
                    _ => Fold::Extreme,
                };
                let width = match (&fold, self.dialect) {
                    (Fold::SumInt, Dialect::Sqlite) => 2,
                    (Fold::Average, Dialect::Sqlite) => 3,
                    (Fold::Average, Dialect::Postgres) => 2,
                    _ => 1,
                };
                Folded {
                    fold,
                    width,
                    wrong,
                    ty: aggregate.ty.clone(),
                    name: aggregate.name.clone(),
                }
            })
            .collect()
    }

    fn can_equal(&self, key: &[Value]) -> bool {
        self.request.by.iter().zip(key).all(|(name, value)| {
            let column = self.table.column(name).expect("compiled before");
            key_value(&column.sql.kind, value, self.dialect).is_some()
        })
    }

    /// The statement for `keys` (each with its index), and the number of its
    /// parameters.
    fn build(&self, keys: &[(usize, &Vec<Value>)]) -> Option<(Statement, usize)> {
        let request = self.request;
        // Whether the order of the rows shows: in the result, or in which of
        // them a limit takes.
        let ordered = request.aggregate.is_none() || request.limit.is_some();
        let row_order = self.table.row_order.as_deref();
        if ordered && row_order.is_none() && !request.is_empty() {
            return None;
        }
        let mut builder = Builder::new(self.table, self.dialect);
        let keyed = !request.by.is_empty();
        let mut with = String::new();
        let mut from = String::new();
        let table = match &self.table.namespace {
            Some(namespace) => format!("{}.{}", quote(namespace), quote(&self.table.name)),
            None => quote(&self.table.name),
        };
        if keyed {
            let mut on = Vec::new();
            let mut columns = Vec::new();
            for (i, name) in request.by.iter().enumerate() {
                let column = self.table.column(name)?;
                let (operand, ty) = column.sql.key.as_ref()?;
                on.push(format!("{} = k.k{i}", builder.operand(column, operand)));
                columns.push((column, ty.clone()));
            }
            let names: Vec<String> = (0..columns.len()).map(|i| format!("k{i}")).collect();
            let names = names.join(", ");
            match self.dialect {
                Dialect::Postgres => {
                    let arrays: Vec<String> = columns
                        .iter()
                        .enumerate()
                        .map(|(i, (column, ty))| {
                            let texts = keys
                                .iter()
                                .filter_map(|(_, key)| {
                                    key_value(&column.sql.kind, &key[i], self.dialect)
                                })
                                .map(|value| match value {
                                    Value::Text(text) => text.to_string(),
                                    other => panic!("{other:?} is not the text of a key"),
                                })
                                .collect();
                            let place = builder.bind(Parameter::Many(texts));
                            format!("{place}::text[]::{ty}[]")
                        })
                        .collect();
                    let _ = write!(
                        from,
                        "unnest({}) WITH ORDINALITY AS k({names}, ord) JOIN {table} AS t ON {}",
                        arrays.join(", "),
                        on.join(" AND ")
                    );
                }
                Dialect::Sqlite => {
                    let rows: Vec<String> = keys
                        .iter()
                        .map(|(index, key)| {
                            let places: Vec<String> = columns
                                .iter()
                                .enumerate()
                                .map(|(i, (column, _))| {
                                    let value = key_value(&column.sql.kind, &key[i], self.dialect);
                                    builder.bind(Parameter::One(value.unwrap_or(Value::Null)))
                                })
                                .collect();
                            format!("({index}, {})", places.join(", "))
                        })
                        .collect();
                    // With no keys, a list of them with no rows.
                    let rows = if rows.is_empty() {
                        let nulls = vec!["NULL"; columns.len() + 1].join(", ");
                        format!("SELECT {nulls} WHERE 0")
                    } else {
                        format!("VALUES {}", rows.join(", "))
                    };
                    let _ = write!(with, "WITH k(ord, {names}) AS ({rows}) ");
                    let _ = write!(from, "k JOIN {table} AS t ON {}", on.join(" AND "));
                }
            }
        } else {
            let _ = write!(from, "{table} AS t");
        }
        let key_index = match self.dialect {
            Dialect::Postgres => "k.ord - 1",
            Dialect::Sqlite => "k.ord",
        };

        // Each condition keeps the rows that pass it and those with an error
        // value in what it reads, of the rows the conditions before it keep:
        // a row that one drops raises nothing in another.
        let mut conditions = Vec::new();
        for condition in &request.filter {
            let sql = builder.expression(condition)?;
            if sql.kind != SqlKind::Bool {
                return None;
            }
            let mut condition = sql.equality?;
            let unsure: Vec<String> = sql.wrong.into_iter().chain(sql.differs).collect();
            if !unsure.is_empty() {
                condition = format!("({condition} OR {})", unsure.join(" OR "));
            }
            conditions.push(condition);
        }
        // Where the order does not show it is checked, and left out with its
        // parameters.
        let bound = builder.parameters.len();
        let mut order = Vec::new();
        for (expression, direction) in &request.order {
            let sql = builder.expression(expression)?;
            let unsure = !sql.wrong.is_empty() || !sql.differs.is_empty();
            if unsure || sql.literal.is_some() {
                return None;
            }
            let direction = match direction {
                Direction::Ascending => "ASC NULLS LAST",
                Direction::Descending => "DESC NULLS FIRST",
            };
            order.push(format!("{} {direction}", sql.order?));
        }
        if ordered {
            let terms = row_order.into_iter().flatten();
            order.extend(terms.map(|term| format!("t.{term}")));
        } else {
            builder.parameters.truncate(bound);
            order.clear();
        }

        // What is selected from the rows, and what of that the aggregates give.
        let mut select: Vec<String> = Vec::new();
        let mut columns: Vec<NqlType> = Vec::new();
        let mut aggregates: Vec<String> = Vec::new();
        let int = || NqlType::primitive(&PrimitiveType::new("int"), true);
        match &request.aggregate {
            None => {
                for column in &self.table.columns {
                    if request.uses(&column.name) {
                        select.push(builder.operand(column, &column.sql.select));
                        columns.push(column.ty.clone());
                    }
                }
                let known = |name: &String| self.table.column(name).is_some();
                if !request.fields.iter().flatten().all(known) {
                    return None;
                }
            }
            Some(list) => {
                for aggregate in list {
                    self.aggregate(
                        &mut builder,
                        aggregate,
                        &mut select,
                        &mut aggregates,
                        &mut columns,
                    )?;
                }
            }
        }
        if keyed {
            columns.insert(0, int());
        }

        let windowed = keyed && request.limit.is_some();
        let mut inner: Vec<String> = Vec::new();
        if keyed {
            inner.push(format!("{key_index} AS nq_key"));
        }
        inner.extend(
            select
                .iter()
                .enumerate()
                .map(|(i, s)| format!("{s} AS c{i}")),
        );
        if windowed {
            let by = match order.is_empty() {
                true => String::new(),
                false => format!(" ORDER BY {}", order.join(", ")),
            };
            inner.push(format!(
                "row_number() OVER (PARTITION BY k.ord{by}) AS nq_row"
            ));
        }
        if inner.is_empty() {
            inner.push("1 AS nq_one".to_string());
        }
        let mut rows = format!("SELECT {} FROM {from}", inner.join(", "));
        if !conditions.is_empty() {
            let _ = write!(rows, " WHERE {}", conditions.join(" AND "));
        }
        if !windowed && !order.is_empty() {
            let mut by = order.clone();
            if keyed {
                by.insert(0, "k.ord".to_string());
            }
            let _ = write!(rows, " ORDER BY {}", by.join(", "));
        }
        if let Some(limit) = request.limit {
            let count = |n: u64| Value::Int(i64::try_from(n).unwrap_or(i64::MAX));
            if windowed {
                let skip = builder.integer(count(limit.skip));
                rows = format!("SELECT * FROM ({rows}) AS w WHERE nq_row > {skip}");
                if let Some(take) = limit.take {
                    let end = builder.integer(count(limit.skip.saturating_add(take)));
                    let _ = write!(rows, " AND nq_row <= {end}");
                }
            } else {
                match (limit.take, self.dialect) {
                    (Some(take), _) => {
                        let _ = write!(rows, " LIMIT {}", builder.integer(count(take)));
                    }
                    (None, Dialect::Sqlite) => rows.push_str(" LIMIT -1"),
                    (None, Dialect::Postgres) => {}
                }
                let _ = write!(rows, " OFFSET {}", builder.integer(count(limit.skip)));
            }
        }

        let sql = if request.aggregate.is_some() {
            let mut outer = aggregates;
            if keyed {
                outer.insert(0, "nq_key".to_string());
            }
            if outer.is_empty() {
                outer.push("1".to_string());
            }
            let mut sql = format!("{with}SELECT {} FROM ({rows}) AS q", outer.join(", "));
            if keyed {
                sql.push_str(" GROUP BY nq_key");
            }
            sql
        } else if windowed {
            let mut outer = vec!["nq_key".to_string()];
            outer.extend((0..select.len()).map(|i| format!("c{i}")));
            format!(
                "{with}SELECT {} FROM ({rows}) AS q ORDER BY nq_key, nq_row",
                outer.join(", ")
            )
        } else {
            format!("{with}{rows}")
        };
        let count = builder.parameters.len();
        let statement = Statement {
            sql,
            parameters: builder.parameters,
            columns,
        };
        Some((statement, count))
    }

    /// Adds what one aggregate selects from the rows and folds them with.
    fn aggregate(
        &self,
        builder: &mut Builder<'_>,
        aggregate: &Aggregation,
        select: &mut Vec<String>,
        folds: &mut Vec<String>,
        columns: &mut Vec<NqlType>,
    ) -> Option<()> {
        let int = NqlType::primitive(&PrimitiveType::new("int"), true);
        let text = NqlType::primitive(&PrimitiveType::new("text"), true);
        let name = &*aggregate.function;
        let Some(operand) = &aggregate.operand else {
            if name != "count" {
                return None;
            }
            folds.push("count(*)".to_string());
            columns.push(int);
            return Some(());
        };
        let sql = builder.expression(operand)?;
        // Both SQL and NQL leave nulls out.
        if matches!(name, "any" | "all") {
            return self.decide(name, sql, select, folds, columns);
        }
        let column = format!("c{}", select.len());
        let integer = matches!(sql.kind, SqlKind::Int { .. });
        match name {
            "sum" => match aggregate.ty.domain() {
                Domain::Integer { .. } if integer => match self.dialect {
                    Dialect::Postgres => {
                        folds.push(format!("sum({column})::text"));
                        columns.push(text);
                    }
                    Dialect::Sqlite => {
                        folds.push(format!("sum({column} >> 32)"));
                        folds.push(format!("sum({column} & 4294967295)"));
                        columns.extend([int.clone(), int.clone()]);
                    }
                },
                // SQLite holds its decimals as floats, whose sum is rounded.
                // NQL rounds too where 38 digits do not hold a sum, one
                // addition at a time, which these digits are far from.
                Domain::Decimal { .. }
                    if matches!(sql.kind, SqlKind::Decimal { precision: Some(p) } if p <= 28)
                        && self.dialect == Dialect::Postgres =>
                {
                    folds.push(format!("sum({column})::text"));
                    columns.push(text);
                }
                // A float sum depends on the order it is added in.
                _ => return None,
            },
            "min" | "max" => {
                let unordered = matches!(sql.kind, SqlKind::Bool | SqlKind::Bytes | SqlKind::Other);
                // Values that compare otherwise need the database's own of
                // NQL's `min`.
                if unordered || (!sql.differs.is_empty() && sql.extreme.is_none()) {
                    return None;
                }
                folds.push(match &sql.extreme {
                    Some(suffix) => format!("nql_{name}_{suffix}({column})"),
                    None => format!("{name}({column})"),
                });
                // Read as the column it is taken from.
                let of = match operand {
                    RowExpr::Field(field, _) => self.table.column(field),
                    _ => None,
                };
                columns.push(match of {
                    Some(of) => optional(of.ty.clone()),
                    None => optional_type(aggregate),
                });
            }
            "avg" => {
                // Exact in floats only while the sum stays below 2^53.
                let small = matches!(sql.kind, SqlKind::Int { min, max }
                    if min >= i32::MIN.into() && max <= i32::MAX.into());
                if !small {
                    return None;
                }
                match self.dialect {
                    Dialect::Postgres => {
                        folds.push(format!("sum({column})::text"));
                        columns.push(text);
                    }
                    Dialect::Sqlite => {
                        folds.push(format!("sum({column} >> 32)"));
                        folds.push(format!("sum({column} & 4294967295)"));
                        columns.extend([int.clone(), int.clone()]);
                    }
                }
                folds.push(format!("count({column})"));
                columns.push(int);
            }
            _ => return None,
        }
        let value = match name {
            // Its own function reads the values as they are stored.
            "min" | "max" if sql.extreme.is_some() => match operand {
                RowExpr::Field(field, _) => {
                    let column = self.table.column(field)?;
                    builder.operand(column, "{}")
                }
                _ => return None,
            },
            "min" | "max" => sql.order?,
            _ => sql.equality?,
        };
        select.push(value);
        self.flag(&sql.wrong, select, folds, columns);
        Some(())
    }

    /// `any` or `all`: the greatest or the least of the conditions. A row
    /// with an error value is left out of it and flagged.
    fn decide(
        &self,
        name: &str,
        sql: Sql,
        select: &mut Vec<String>,
        folds: &mut Vec<String>,
        columns: &mut Vec<NqlType>,
    ) -> Option<()> {
        if sql.kind != SqlKind::Bool || !sql.differs.is_empty() {
            return None;
        }
        let mut value = sql.equality?;
        if !sql.wrong.is_empty() {
            let wrong = sql.wrong.join(" OR ");
            value = format!("CASE WHEN {wrong} THEN NULL ELSE {value} END");
        }
        let column = format!("c{}", select.len());
        let function = match (self.dialect, name) {
            (Dialect::Postgres, "any") => "bool_or",
            (Dialect::Postgres, _) => "bool_and",
            (Dialect::Sqlite, "any") => "max",
            (Dialect::Sqlite, _) => "min",
        };
        folds.push(format!("{function}({column})"));
        columns.push(NqlType::primitive(&PrimitiveType::bool(), true));
        select.push(value);
        self.flag(&sql.wrong, select, folds, columns);
        Some(())
    }

    /// Where a row may hold an error value, asks whether one did.
    fn flag(
        &self,
        wrong: &[String],
        select: &mut Vec<String>,
        folds: &mut Vec<String>,
        columns: &mut Vec<NqlType>,
    ) {
        if wrong.is_empty() {
            return;
        }
        let column = format!("c{}", select.len());
        select.push(format!("({})", wrong.join(" OR ")));
        let (fold, ty) = match self.dialect {
            Dialect::Postgres => (format!("bool_or({column})"), PrimitiveType::bool()),
            Dialect::Sqlite => (format!("max({column})"), PrimitiveType::new("int")),
        };
        folds.push(fold);
        columns.push(NqlType::primitive(&ty, true));
    }
}

fn optional(ty: NqlType) -> NqlType {
    nql::package::optional(ty)
}

fn optional_type(aggregate: &Aggregation) -> NqlType {
    NqlType::primitive(&aggregate.ty, true)
}

impl Folded {
    /// The aggregate, from the database's columns. A null is that of no
    /// values.
    fn value(&self, parts: Vec<Value>) -> Value {
        let number = |part: &Value| match part {
            Value::Int(n) => i128::from(*n),
            Value::Text(text) => text.parse().expect("an integer sum"),
            _ => 0,
        };
        let halves = |parts: &[Value]| match parts {
            [text] => number(text),
            [high, low] => (number(high) << 32) + number(low),
            _ => unreachable!("a sum is one column or two"),
        };
        match self.fold {
            Fold::Count | Fold::Extreme => parts.into_iter().next().expect("a column"),
            Fold::Deciding(decides) => match parts[0] {
                Value::Null => Value::Bool(!decides),
                ref value => value.clone(),
            },
            Fold::SumInt => match i64::try_from(halves(&parts)) {
                Ok(sum) => Value::Int(sum),
                Err(_) => Value::Error("integer overflow".into()),
            },
            Fold::SumDecimal => match &parts[0] {
                Value::Text(text) => match text.parse::<Decimal>() {
                    Ok(sum) => Value::Decimal(sum),
                    Err(_) => {
                        let message = format!("{}: {text} is not a {:?}", self.name, self.ty);
                        Value::Error(message.into())
                    }
                },
                _ => Value::Decimal(Decimal::ZERO),
            },
            Fold::Average => {
                let (count, sum) = parts.split_last().expect("columns");
                match number(count) {
                    0 => Value::Null,
                    count => Value::Float(halves(sum) as f64 / count as f64),
                }
            }
        }
    }
}

/// The value a column of `kind` is compared with for the key `value`, or None
/// where no value of the column equals it. For Postgres it is its text.
fn key_value(kind: &SqlKind, value: &Value, dialect: Dialect) -> Option<Value> {
    if *value == Value::Null {
        // Only `describe` gives a null key.
        return Some(Value::Text("".into()));
    }
    let value = match (kind, value) {
        (SqlKind::Int { .. }, Value::Int(_)) => value.clone(),
        (SqlKind::Int { .. }, Value::Decimal(d)) => Value::Int(i64::try_from(d.to_i128()?).ok()?),
        (SqlKind::Int { .. }, Value::Bool(b)) => Value::Int(i64::from(*b)),
        (SqlKind::Float, Value::Int(_) | Value::Float(_)) => value.clone(),
        (SqlKind::Decimal { .. }, Value::Int(_) | Value::Decimal(_)) => value.clone(),
        // Postgres fails on a key that is not a uuid; only its canonical text
        // equals one.
        (SqlKind::Opaque(name), Value::Text(text)) if name == "uuid" && !is_uuid(text) => {
            return None
        }
        (SqlKind::Text | SqlKind::Enum { .. } | SqlKind::Opaque(_), Value::Text(_)) => {
            value.clone()
        }
        (SqlKind::Bool, Value::Bool(_)) => value.clone(),
        (SqlKind::Date, Value::Date(_)) => value.clone(),
        (SqlKind::Timestamp { .. }, Value::Timestamp(_)) => value.clone(),
        (SqlKind::Bytes, Value::Bytes(_)) => value.clone(),
        _ => return None,
    };
    match dialect {
        Dialect::Postgres => postgres_text(kind, &value).map(|text| Value::Text(text.into())),
        Dialect::Sqlite => sqlite_value(&value),
    }
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => matches!(b, b'0'..=b'9' | b'a'..=b'f'),
        })
}

/// The text Postgres reads `value` from, or None where it cannot hold it.
fn postgres_text(kind: &SqlKind, value: &Value) -> Option<String> {
    let year = |seconds: i64| {
        (1..=9999).contains(
            &Timestamp {
                secs: seconds,
                nanos: 0,
            }
            .year(),
        )
    };
    Some(match value {
        Value::Bool(b) => b.to_string(),
        Value::Int(n) => n.to_string(),
        Value::Float(x) if x.is_nan() => "NaN".to_string(),
        Value::Float(x) if x.is_infinite() => {
            format!("{}Infinity", if *x < 0.0 { "-" } else { "" })
        }
        Value::Float(x) => format!("{x:e}"),
        Value::Decimal(d) => d.to_string(),
        Value::Text(text) if !text.contains('\0') => text.to_string(),
        Value::Bytes(bytes) => {
            let mut hex = String::from("\\x");
            for byte in bytes.iter() {
                let _ = write!(hex, "{byte:02x}");
            }
            hex
        }
        Value::Date(days) if year(i64::from(*days) * 86_400) => text_form(value, &Domain::Date),
        Value::Timestamp(t) if year(t.secs) && t.fraction_digits() <= 6 => {
            t.format(*kind == SqlKind::Timestamp { zoned: true })
        }
        _ => return None,
    })
}

/// A date as SQLite's own functions write it.
fn sqlite_date(days: i32) -> Option<String> {
    let text = text_form(&Value::Date(days), &Domain::Date);
    let plain = text.len() == 10 && !text.starts_with(['-', '+']);
    plain.then_some(text)
}

/// `value` as SQLite is given it, or None where it has no value that compares
/// the same.
fn sqlite_value(value: &Value) -> Option<Value> {
    match value {
        Value::Bool(b) => Some(Value::Int(i64::from(*b))),
        // SQLite holds a NaN as null.
        Value::Float(x) if x.is_nan() => None,
        Value::Int(_) | Value::Float(_) | Value::Text(_) | Value::Bytes(_) => Some(value.clone()),
        Value::Decimal(d) => match d.to_i128() {
            Some(n) => i64::try_from(n).ok().map(Value::Int),
            // Compared with floats, each read as its shortest decimal.
            None => (Decimal::from_f64(d.to_f64()) == Some(*d)).then(|| Value::Float(d.to_f64())),
        },
        _ => None,
    }
}

#[derive(PartialEq)]
enum Family<'a> {
    Number,
    Text,
    Bool,
    Date,
    Timestamp(bool),
    Bytes,
    Opaque(&'a str),
}

fn family(kind: &SqlKind) -> Option<Family<'_>> {
    Some(match kind {
        SqlKind::Int { .. } | SqlKind::Float | SqlKind::Decimal { .. } => Family::Number,
        SqlKind::Text | SqlKind::Enum { .. } => Family::Text,
        SqlKind::Bool => Family::Bool,
        SqlKind::Date => Family::Date,
        SqlKind::Timestamp { zoned } => Family::Timestamp(*zoned),
        SqlKind::Bytes => Family::Bytes,
        SqlKind::Opaque(name) => Family::Opaque(name),
        SqlKind::Other => return None,
    })
}

impl<'a> Builder<'a> {
    fn new(table: &'a Table, dialect: Dialect) -> Builder<'a> {
        Builder {
            table,
            dialect,
            parameters: Vec::new(),
        }
    }

    fn operand(&self, column: &Column, template: &str) -> String {
        template.replace("{}", &format!("t.{}", quote(&column.name)))
    }

    /// The placeholder of a new parameter.
    fn bind(&mut self, parameter: Parameter) -> String {
        self.parameters.push(parameter);
        let n = self.parameters.len();
        match self.dialect {
            Dialect::Sqlite => format!("?{n}"),
            Dialect::Postgres => format!("${n}"),
        }
    }

    /// A limit or an offset.
    fn integer(&mut self, value: Value) -> String {
        match (self.dialect, value) {
            (Dialect::Postgres, Value::Int(n)) => {
                let place = self.bind(Parameter::One(Value::Text(n.to_string().into())));
                format!("{place}::text::int8")
            }
            (_, value) => self.bind(Parameter::One(value)),
        }
    }

    fn expression(&mut self, expression: &RowExpr) -> Option<Sql> {
        match expression {
            RowExpr::Field(name, _) => {
                let column = self.table.column(name)?;
                let sql = &column.sql;
                let at =
                    |template: &Option<String>| template.as_ref().map(|t| self.operand(column, t));
                // An enum's own order is the column's; `sql.order` is its text's.
                let own = match &sql.kind {
                    SqlKind::Enum { .. } => at(&Some("{}".to_string())),
                    _ => at(&sql.order),
                };
                Some(Sql {
                    kind: sql.kind.clone(),
                    equality: at(&sql.equality),
                    order: own,
                    text: at(&sql.order),
                    listed: None,
                    nullable: column.ty.optional,
                    null_test: sql.null_test,
                    literal: None,
                    wrong: at(&sql.wrong).into_iter().collect(),
                    differs: at(&sql.differs).into_iter().collect(),
                    extreme: sql.extreme.clone(),
                })
            }
            RowExpr::Literal(value, ty) => self.literal(value, ty),
            RowExpr::Call(name, arguments, ty) => {
                let arguments: Vec<Sql> = arguments
                    .iter()
                    .map(|a| self.expression(a))
                    .collect::<Option<_>>()?;
                self.call(name, arguments, ty)
            }
        }
    }

    fn literal(&mut self, value: &Value, ty: &PrimitiveType) -> Option<Sql> {
        let kind = match ty.domain() {
            Domain::Bool => SqlKind::Bool,
            Domain::Integer { .. } => match value {
                Value::Int(n) => SqlKind::Int { min: *n, max: *n },
                Value::Null => SqlKind::Int { min: 0, max: 0 },
                _ => SqlKind::Decimal {
                    precision: Some(38),
                },
            },
            Domain::Decimal { .. } => SqlKind::Decimal {
                precision: Some(38),
            },
            Domain::Float { .. } => SqlKind::Float,
            Domain::Text { .. } | Domain::OneOf(_) => SqlKind::Text,
            Domain::Date => SqlKind::Date,
            Domain::Timestamp { zoned, .. } => SqlKind::Timestamp { zoned: *zoned },
            Domain::Bytes { .. } => SqlKind::Bytes,
            Domain::Opaque(name) => SqlKind::Opaque(name.to_string()),
            Domain::Type | Domain::Dynamic => return None,
        };
        // The value in the representation of its kind.
        let value = match (&kind, value) {
            (_, Value::Null) => Value::Null,
            (SqlKind::Float, Value::Int(n)) => Value::Float(*n as f64),
            (SqlKind::Float, Value::Decimal(d)) => Value::Float(d.to_f64()),
            (SqlKind::Float, Value::Float(_))
            | (SqlKind::Int { .. }, Value::Int(_))
            | (SqlKind::Decimal { .. }, Value::Int(_) | Value::Decimal(_))
            | (SqlKind::Text | SqlKind::Opaque(_), Value::Text(_))
            | (SqlKind::Bool, Value::Bool(_))
            | (SqlKind::Date, Value::Date(_))
            | (SqlKind::Timestamp { .. }, Value::Timestamp(_))
            | (SqlKind::Bytes, Value::Bytes(_)) => value.clone(),
            _ => return None,
        };
        let sql = match self.dialect {
            Dialect::Sqlite => {
                let bound = match value {
                    Value::Null => Value::Null,
                    // As the columns are compared: ISO texts, years of four
                    // digits, a space before the time.
                    Value::Date(days) => Value::Text(sqlite_date(days)?.into()),
                    Value::Timestamp(t) => {
                        sqlite_date(i32::try_from(t.days()).ok()?)?;
                        Value::Text(t.format(false).replace('T', " ").into())
                    }
                    ref present => sqlite_value(present)?,
                };
                self.bind(Parameter::One(bound))
            }
            Dialect::Postgres => {
                let cast = match &kind {
                    SqlKind::Int { .. } => "int8",
                    SqlKind::Float => "float8",
                    SqlKind::Decimal { .. } => "numeric",
                    SqlKind::Text | SqlKind::Opaque(_) => "text",
                    // No literal is of this kind.
                    SqlKind::Enum { .. } => return None,
                    SqlKind::Bool => "bool",
                    SqlKind::Date => "date",
                    SqlKind::Timestamp { zoned: true } => "timestamptz",
                    SqlKind::Timestamp { zoned: false } => "timestamp",
                    SqlKind::Bytes => "bytea",
                    SqlKind::Other => return None,
                };
                let text = match &value {
                    Value::Null => Value::Null,
                    present => Value::Text(postgres_text(&kind, present)?.into()),
                };
                let place = self.bind(Parameter::One(text));
                format!("{place}::text::{cast}")
            }
        };
        let order = match (self.dialect, &kind) {
            (Dialect::Postgres, SqlKind::Text | SqlKind::Opaque(_)) => {
                format!("{sql} COLLATE \"C\"")
            }
            _ => sql.clone(),
        };
        let listed = match ty.domain() {
            Domain::OneOf(texts) => Some(texts.clone()),
            _ => None,
        };
        Some(Sql {
            kind,
            equality: Some(sql),
            order: Some(order.clone()),
            text: Some(order),
            listed,
            nullable: value == Value::Null,
            null_test: true,
            literal: Some(value),
            wrong: Vec::new(),
            differs: Vec::new(),
            extreme: None,
        })
    }

    fn call(&mut self, name: &str, arguments: Vec<Sql>, ty: &PrimitiveType) -> Option<Sql> {
        let nullable = arguments.iter().any(|a| a.nullable);
        let wrong: Vec<String> = arguments.iter().flat_map(|a| a.wrong.clone()).collect();
        let differs: Vec<String> = arguments.iter().flat_map(|a| a.differs.clone()).collect();
        let computed = |sql: String, kind: SqlKind, nullable: bool| {
            let mut sql = Sql::computed(sql, kind, nullable, wrong.clone());
            sql.differs = differs.clone();
            sql
        };
        let mut arguments = arguments.into_iter();
        let first = arguments.next()?;
        let second = arguments.next();
        if arguments.next().is_some() {
            return None;
        }
        let bool_of = |sql| Some(computed(sql, SqlKind::Bool, nullable));
        match (name, second) {
            ("not", None) if first.kind == SqlKind::Bool => {
                bool_of(format!("(NOT {})", first.equality?))
            }
            ("has_value", None) if first.null_test => {
                let operand = first.equality.or(first.order)?;
                let sql = format!("({operand} IS NOT NULL)");
                Some(computed(sql, SqlKind::Bool, false))
            }
            // A null is what the other says; of bools, which a condition is.
            ("??", Some(second)) => {
                if first.kind != SqlKind::Bool || second.kind != SqlKind::Bool {
                    return None;
                }
                let (a, b) = (first.equality?, second.equality?);
                let sql = format!("coalesce({a}, {b})");
                Some(Sql::computed(sql, SqlKind::Bool, second.nullable, wrong))
            }
            ("and" | "or", Some(second)) => {
                if first.kind != SqlKind::Bool || second.kind != SqlKind::Bool {
                    return None;
                }
                let operator = name.to_uppercase();
                let (a, b) = (first.equality?, second.equality?);
                bool_of(format!("({a} {operator} {b})"))
            }
            ("=" | "!=" | "<" | "<=" | ">" | ">=", Some(second)) => {
                bool_of(self.comparison(name, first, second)?)
            }
            ("starts_with" | "contains", Some(second)) => {
                if first.kind != SqlKind::Text || second.kind != SqlKind::Text {
                    return None;
                }
                let (text, part) = (first.text?, second.text?);
                bool_of(match (self.dialect, name) {
                    (Dialect::Sqlite, "starts_with") => format!("(instr({text}, {part}) = 1)"),
                    (Dialect::Sqlite, _) => format!("(instr({text}, {part}) > 0)"),
                    (Dialect::Postgres, "starts_with") => format!("starts_with({text}, {part})"),
                    (Dialect::Postgres, _) => format!("(strpos({text}, {part}) > 0)"),
                })
            }
            ("+" | "-" | "*", Some(second)) => {
                if !matches!(ty.domain(), Domain::Integer { .. }) {
                    return None;
                }
                let (kind, a, b) = (
                    bounds(name, &first.kind, &second.kind)?,
                    first.equality?,
                    second.equality?,
                );
                let sql = match self.dialect {
                    Dialect::Sqlite => format!("({a} {name} {b})"),
                    Dialect::Postgres => format!("({a}::int8 {name} {b}::int8)"),
                };
                Some(computed(sql, kind, nullable))
            }
            // Division has error values; `lower` and `upper` differ on Unicode.
            _ => None,
        }
    }

    fn comparison(&self, name: &str, first: Sql, second: Sql) -> Option<String> {
        if family(&first.kind)? != family(&second.kind)? {
            return None;
        }
        let equality = matches!(name, "=" | "!=");
        let literal = first.literal.is_some() || second.literal.is_some();
        // Two columns state their collation, which may differ.
        let operand = |sql: &Sql| match equality && literal {
            true => sql.equality.clone(),
            false => sql.text.clone(),
        };
        let own = |sql: &Sql| sql.order.clone();
        let (mut a, mut b) = match (equality, &first.kind, &second.kind) {
            (true, ..) => (operand(&first)?, operand(&second)?),
            // Two enums of one type in its order; of two types, refused.
            (false, SqlKind::Enum { name: x, .. }, SqlKind::Enum { name: y, .. }) => {
                (x == y).then_some(())?;
                (own(&first)?, own(&second)?)
            }
            // A literal of the enum is cast to it (one that is no label of it
            // is refused); any other text is compared with the enum's text.
            (false, SqlKind::Enum { name, labels }, _)
                if second.listed.as_ref() == Some(labels) =>
            {
                second.labelled().then_some(())?;
                (own(&first)?, format!("{}::{name}", second.equality?))
            }
            (false, _, SqlKind::Enum { name, labels }) if first.listed.as_ref() == Some(labels) => {
                first.labelled().then_some(())?;
                (format!("{}::{name}", first.equality?), own(&second)?)
            }
            _ => (operand(&first)?, operand(&second)?),
        };
        let operator = if name == "!=" { "<>" } else { name };
        let float = first.kind == SqlKind::Float || second.kind == SqlKind::Float;
        if !float {
            return Some(format!("({a} {operator} {b})"));
        }
        // An int or decimal against a float is compared as a float, as NQL
        // converts it.
        for (sql, kind) in [(&mut a, &first.kind), (&mut b, &second.kind)] {
            match kind {
                SqlKind::Float => {}
                SqlKind::Decimal { precision: None } => return None,
                _ => {
                    *sql = match self.dialect {
                        Dialect::Sqlite => format!("CAST({sql} AS REAL)"),
                        Dialect::Postgres => format!("({sql})::float8"),
                    }
                }
            }
        }
        Some(match self.dialect {
            Dialect::Sqlite => format!("({a} {operator} {b})"),
            // Postgres has NaN equal to itself and above every number.
            Dialect::Postgres => {
                let nan = if name == "!=" { "TRUE" } else { "FALSE" };
                format!(
                    "(CASE WHEN {a} IS NULL OR {b} IS NULL THEN NULL \
                     WHEN {a} = 'NaN'::float8 OR {b} = 'NaN'::float8 THEN {nan} \
                     ELSE {a} {operator} {b} END)"
                )
            }
        })
    }
}

/// The kind of integer arithmetic on two kinds, or None where it can overflow.
fn bounds(name: &str, a: &SqlKind, b: &SqlKind) -> Option<SqlKind> {
    let (SqlKind::Int { min: a0, max: a1 }, SqlKind::Int { min: b0, max: b1 }) = (a, b) else {
        return None;
    };
    let ends: Vec<i128> = [a0, a1]
        .iter()
        .flat_map(|&&a| [b0, b1].map(|&b| (i128::from(a), i128::from(b))))
        .map(|(a, b)| match name {
            "+" => a + b,
            "-" => a - b,
            _ => a * b,
        })
        .collect();
    Some(SqlKind::Int {
        min: i64::try_from(*ends.iter().min()?).ok()?,
        max: i64::try_from(*ends.iter().max()?).ok()?,
    })
}

/// `value`, each error value in it saying which column it is of.
pub(crate) fn located(value: Value, place: &dyn Fn() -> String) -> Value {
    match value {
        Value::Error(message) => Value::Error(format!("{}: {message}", place()).into()),
        Value::List(items) => Value::List(items.into_iter().map(|v| located(v, place)).collect()),
        Value::Struct(items) => {
            Value::Struct(items.into_iter().map(|v| located(v, place)).collect())
        }
        value => value,
    }
}
