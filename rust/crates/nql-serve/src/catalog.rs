//! What a client can ask about the catalog: psql's `\dt`, `\d` and `\d name`,
//! and plain queries of `information_schema.tables` and `.columns`. The tables
//! are the names that are lists.

use std::sync::Arc;

use nql::package::prelude::{primitive, NqlType, Value};
use nql::session::Session;
use nql::types::element::{Kind, PrimitiveType};

use crate::columns::{Column, PgType, Shape};
use crate::compat::Answer;

/// The object id of the first table; the others follow.
const FIRST_OID: usize = 16_384;

pub struct Table {
    /// `public`, or for a list of a struct's, the struct's name.
    pub schema: String,
    pub name: String,
    pub columns: Vec<Column>,
}

impl Table {
    /// As a query names it.
    pub fn path(&self) -> String {
        match self.schema.as_str() {
            "public" => self.name.clone(),
            schema => format!("{schema}.{}", self.name),
        }
    }
}

/// The session's names whose values are lists, and the lists of each name
/// whose value is one struct, as `shop.customers`. The input's are names by
/// themselves.
pub fn tables(session: &Session) -> Vec<Table> {
    let is_list = |ty: &NqlType| matches!(ty.kind, Kind::List(_));
    let reader = |name: &str| {
        let source = session.source(name)?;
        Some(Arc::as_ptr(&source.reader).cast::<()>())
    };
    // Another name of the input lists nothing again.
    let input = reader("it");
    let mut tables = Vec::new();
    let mut add = |schema: &str, name: &str, ty: &NqlType| {
        tables.push(Table {
            schema: schema.to_string(),
            name: name.to_string(),
            columns: Shape::of(ty).columns,
        });
    };
    for (name, ty) in session.schema().roots {
        let Ok(ty) = ty else { continue };
        match &ty.kind {
            Kind::List(_) => add("public", &name, &ty),
            Kind::Struct(record) => {
                if name != "it" && input.is_some() && reader(&name) == input {
                    continue;
                }
                let schema = match name.as_str() {
                    "it" => "public",
                    name => name,
                };
                for field in record.fields.iter().filter(|f| is_list(&f.ty)) {
                    add(schema, &field.name, &field.ty);
                }
                for link in record.links.iter().flat_map(|links| links.all()) {
                    if is_list(&link.ty) && record.link(&link.name).is_some() {
                        add(schema, &link.name, &link.ty);
                    }
                }
            }
            _ => {}
        }
    }
    tables.sort_by(|a, b| (&a.schema, &a.name).cmp(&(&b.schema, &b.name)));
    tables
}

/// The answer to `query`, where it is one of the catalog's that are known.
/// `lower` is it in lower case with single spaces.
pub fn answer(query: &str, lower: &str, session: &Session) -> Option<Answer> {
    if lower.contains("from information_schema.") {
        return information_schema(query, session);
    }
    if !lower.contains("pg_catalog.") {
        return None;
    }
    // psycopg asks whether a cursor it could not declare is there to close.
    if lower.starts_with("select 1 from pg_catalog.pg_cursors ") {
        return Some(nothing());
    }
    if lower.contains("from pg_catalog.pg_class c") && lower.contains("as \"schema\"") {
        return list(query, lower, session);
    }
    if lower.starts_with("select c.oid, n.nspname, c.relname from pg_catalog.pg_class c") {
        return find(query, session);
    }
    describe(lower, session)
}

fn text(value: &str) -> Value {
    Value::Text(value.into())
}

fn text_columns<const N: usize>(names: [&str; N]) -> Vec<Column> {
    let ty = primitive(&PrimitiveType::new("text"));
    names.map(|name| Column::new(name, &ty)).to_vec()
}

fn nothing() -> Answer {
    Answer::table(text_columns(["?column?"]), Vec::new(), "SELECT")
}

/// The pattern psql gives for `column`, as `'^(com.*)$'`.
fn pattern<'a>(query: &'a str, column: &str) -> Option<&'a str> {
    let (_, rest) = query.split_once(&format!("{column} OPERATOR(pg_catalog.~) '^("))?;
    Some(rest.split_once(")$'")?.0)
}

/// Whether `name` is of psql's pattern, where `.*` is any text.
fn matches(pattern: &str, name: &str) -> bool {
    match pattern.split_once(".*") {
        None => pattern == name,
        Some((first, rest)) => name.strip_prefix(first).is_some_and(|tail| {
            (0..=tail.len())
                .filter(|i| tail.is_char_boundary(*i))
                .any(|i| matches(rest, &tail[i..]))
        }),
    }
}

/// The tables that psql's patterns in `query` ask for, each with its oid.
fn asked(query: &str, session: &Session) -> impl Iterator<Item = (usize, Table)> {
    let schema = pattern(query, "n.nspname").map(str::to_string);
    let name = pattern(query, "c.relname").map(str::to_string);
    let tables = tables(session).into_iter().enumerate();
    tables
        .map(|(i, table)| (FIRST_OID + i, table))
        .filter(move |(_, table)| {
            let schema = schema.as_ref().is_none_or(|p| matches(p, &table.schema));
            schema && name.as_ref().is_none_or(|p| matches(p, &table.name))
        })
}

/// `\dt`, and `\d` with no name.
fn list(query: &str, lower: &str, session: &Session) -> Option<Answer> {
    let (_, kinds) = lower.split_once("c.relkind in (")?;
    // Views, indexes and the like: there are none.
    let wants_tables = kinds.split(')').next()?.contains("'r'");
    let rows = asked(query, session)
        .filter(|_| wants_tables)
        .map(|(_, t)| vec![text(&t.schema), text(&t.name), text("table"), text("nql")])
        .collect();
    let columns = text_columns(["Schema", "Name", "Type", "Owner"]);
    Some(Answer::table(columns, rows, "SELECT"))
}

/// The first of `\d name`'s queries: which tables the name is of. Without a
/// schema, psql means those of `public`.
fn find(query: &str, session: &Session) -> Option<Answer> {
    let qualified = pattern(query, "n.nspname").is_some();
    let rows = asked(query, session)
        .filter(|(_, table)| qualified || table.schema == "public")
        .map(|(oid, t)| vec![text(&oid.to_string()), text(&t.schema), text(&t.name)])
        .collect();
    let columns = text_columns(["oid", "nspname", "relname"]);
    Some(Answer::table(columns, rows, "SELECT"))
}

/// The rest of `\d name`'s queries, each about one oid: its columns, and much
/// that no table here has.
fn describe(lower: &str, session: &Session) -> Option<Answer> {
    let tables = tables(session);
    let (_, table) = tables.iter().enumerate().find(|(i, _)| {
        let oid = FIRST_OID + i;
        lower.contains(&format!("'{oid}'"))
    })?;
    if lower.starts_with("select c.relchecks, c.relkind,") {
        let row = [
            "0", "r", "f", "f", "f", "f", "f", "f", "f", "", "0", "", "p", "d",
        ];
        let mut row: Vec<Value> = row.into_iter().map(text).collect();
        row.push(Value::Null);
        let names = [
            "relchecks",
            "relkind",
            "relhasindex",
            "relhasrules",
            "relhastriggers",
            "relrowsecurity",
            "relforcerowsecurity",
            "relhasoids",
            "relispartition",
            "?column?",
            "reltablespace",
            "reloftype",
            "relpersistence",
            "relreplident",
            "amname",
        ];
        return Some(Answer::table(text_columns(names), vec![row], "SELECT"));
    }
    if lower.contains("from pg_catalog.pg_attribute a where") {
        let rows = table
            .columns
            .iter()
            .map(|column| {
                let not_null = if column.ty.optional { "f" } else { "t" };
                vec![
                    text(&column.name),
                    text(&type_name(column)),
                    Value::Null,
                    text(not_null),
                    Value::Null,
                    text(""),
                    text(""),
                ]
            })
            .collect();
        let names = [
            "attname",
            "format_type",
            "default",
            "attnotnull",
            "attcollation",
            "attidentity",
            "attgenerated",
        ];
        return Some(Answer::table(text_columns(names), rows, "SELECT"));
    }
    Some(nothing())
}

/// A column's type as Postgres writes it, without its modifier.
fn base_type_name(pg: PgType) -> &'static str {
    match pg {
        PgType::Bool => "boolean",
        PgType::Int2 => "smallint",
        PgType::Int4 => "integer",
        PgType::Int8 => "bigint",
        PgType::Float4 => "real",
        PgType::Float8 => "double precision",
        PgType::Numeric => "numeric",
        PgType::Text => "text",
        PgType::Varchar => "character varying",
        PgType::Bytea => "bytea",
        PgType::Date => "date",
        PgType::Timestamp => "timestamp without time zone",
        PgType::Timestamptz => "timestamp with time zone",
        PgType::Jsonb => "jsonb",
    }
}

/// `numeric`'s precision and scale, from its modifier.
fn digits(column: &Column) -> Option<(i32, i32)> {
    let modifier = column.modifier - 4;
    (column.pg == PgType::Numeric && modifier >= 0).then_some((modifier >> 16, modifier & 0xffff))
}

fn length(column: &Column) -> Option<i32> {
    (column.pg == PgType::Varchar && column.modifier >= 4).then(|| column.modifier - 4)
}

fn type_name(column: &Column) -> String {
    let base = base_type_name(column.pg);
    if let Some((precision, scale)) = digits(column) {
        return format!("{base}({precision},{scale})");
    }
    match length(column) {
        Some(length) => format!("{base}({length})"),
        None => base.to_string(),
    }
}

/// A word, a `'literal'` or a sign of a statement.
#[derive(PartialEq)]
enum Token {
    Word(String),
    Literal(String),
    Sign(char),
}

fn tokens(query: &str) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut rest = query.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            '\'' | '"' => {
                let mut text = String::new();
                loop {
                    match rest.next()? {
                        next if next == c => break,
                        next => text.push(next),
                    }
                }
                tokens.push(match c {
                    '\'' => Token::Literal(text),
                    _ => Token::Word(text),
                });
            }
            c if c.is_alphanumeric() || c == '_' => {
                let mut word = String::from(c);
                while let Some(next) = rest.next_if(|n| n.is_alphanumeric() || *n == '_') {
                    word.push(next);
                }
                tokens.push(Token::Word(word.to_ascii_lowercase()));
            }
            c if c.is_whitespace() => {}
            c => tokens.push(Token::Sign(c)),
        }
    }
    Some(tokens)
}

/// The tokens of a statement that are still to be read.
struct Statement(std::iter::Peekable<std::vec::IntoIter<Token>>);

impl Statement {
    fn takes(&mut self, token: Token) -> bool {
        self.0.next_if_eq(&token).is_some()
    }

    fn word(&mut self, word: &str) -> bool {
        self.takes(Token::Word(word.to_string()))
    }

    fn name(&mut self) -> Option<String> {
        match self.0.next()? {
            Token::Word(word) => Some(word),
            _ => None,
        }
    }

    fn literal(&mut self) -> Option<String> {
        match self.0.next()? {
            Token::Literal(text) => Some(text),
            _ => None,
        }
    }

    fn ended(&mut self) -> bool {
        self.0.peek().is_none()
    }
}

/// `column = 'x'`, `<>`, `in (…)` or `not in (…)`.
struct Condition {
    column: usize,
    values: Vec<String>,
    negated: bool,
}

const TABLES: [&str; 4] = ["table_catalog", "table_schema", "table_name", "table_type"];
const COLUMNS: [&str; 11] = [
    "table_catalog",
    "table_schema",
    "table_name",
    "column_name",
    "ordinal_position",
    "is_nullable",
    "data_type",
    "column_default",
    "character_maximum_length",
    "numeric_precision",
    "numeric_scale",
];
/// Those of `COLUMNS` that are numbers.
const NUMBERS: [&str; 4] = [
    "ordinal_position",
    "character_maximum_length",
    "numeric_precision",
    "numeric_scale",
];

/// The rows of `information_schema.tables` or `.columns`, in the order of
/// schema, table and position.
fn rows(of_columns: bool, session: &Session) -> Vec<Vec<Value>> {
    let number = |n: Option<i32>| n.map_or(Value::Null, |n| Value::Int(n.into()));
    let mut rows = Vec::new();
    for table in tables(session) {
        let of_table = [text("nql"), text(&table.schema), text(&table.name)];
        if !of_columns {
            let mut row = of_table.to_vec();
            row.push(text("BASE TABLE"));
            rows.push(row);
            continue;
        }
        for (i, column) in table.columns.iter().enumerate() {
            let mut row = of_table.to_vec();
            row.extend([
                text(&column.name),
                Value::Int(i as i64 + 1),
                text(if column.ty.optional { "YES" } else { "NO" }),
                text(base_type_name(column.pg)),
                Value::Null,
                number(length(column)),
                number(digits(column).map(|d| d.0)),
                number(digits(column).map(|d| d.1)),
            ]);
            rows.push(row);
        }
    }
    rows
}

/// `select names from information_schema.tables|columns`, with `where` of
/// comparisons with texts joined by `and`, and `order by` the natural order.
/// Anything else is not answered, rather than answered wrongly.
fn information_schema(query: &str, session: &Session) -> Option<Answer> {
    let mut statement = Statement(tokens(query)?.into_iter().peekable());
    if !statement.word("select") {
        return None;
    }
    // Each column asked for, and the name it is given.
    let mut chosen: Vec<(String, String)> = Vec::new();
    let all = statement.takes(Token::Sign('*'));
    if !all {
        loop {
            let column = statement.name()?;
            let name = match statement.word("as") {
                true => statement.name()?,
                false => column.clone(),
            };
            chosen.push((column, name));
            if !statement.takes(Token::Sign(',')) {
                break;
            }
        }
    }
    if !statement.word("from") || !statement.word("information_schema") {
        return None;
    }
    if !statement.takes(Token::Sign('.')) {
        return None;
    }
    let of_columns = match statement.name()?.as_str() {
        "tables" => false,
        "columns" => true,
        _ => return None,
    };
    let names: &[&str] = if of_columns { &COLUMNS } else { &TABLES };
    if all {
        chosen = names
            .iter()
            .map(|n| (n.to_string(), n.to_string()))
            .collect();
    }
    let index = |name: &str| names.iter().position(|n| *n == name);

    let mut conditions = Vec::new();
    if statement.word("where") {
        loop {
            let column = index(&statement.name()?)?;
            let mut negated = statement.word("not");
            let values = if statement.word("in") {
                if !statement.takes(Token::Sign('(')) {
                    return None;
                }
                let mut values = vec![statement.literal()?];
                while statement.takes(Token::Sign(',')) {
                    values.push(statement.literal()?);
                }
                if !statement.takes(Token::Sign(')')) {
                    return None;
                }
                values
            } else {
                if negated {
                    return None;
                }
                if statement.takes(Token::Sign('<')) {
                    negated = statement.takes(Token::Sign('>'));
                    if !negated {
                        return None;
                    }
                } else if statement.takes(Token::Sign('!')) {
                    negated = true;
                    if !statement.takes(Token::Sign('=')) {
                        return None;
                    }
                } else if !statement.takes(Token::Sign('=')) {
                    return None;
                }
                vec![statement.literal()?]
            };
            conditions.push(Condition {
                column,
                values,
                negated,
            });
            if !statement.word("and") {
                break;
            }
        }
    }
    if statement.word("order") {
        if !statement.word("by") {
            return None;
        }
        // The rows are in this order already.
        let mut natural = ["table_schema", "table_name", "ordinal_position"].into_iter();
        loop {
            let column = statement.name()?;
            natural.find(|n| *n == column)?;
            statement.word("asc");
            if !statement.takes(Token::Sign(',')) {
                break;
            }
        }
    }
    statement.takes(Token::Sign(';'));
    if !statement.ended() {
        return None;
    }

    let int = primitive(&PrimitiveType::new("int"));
    let string = primitive(&PrimitiveType::new("text"));
    let mut columns = Vec::new();
    let mut picked = Vec::new();
    for (column, name) in &chosen {
        picked.push(index(column)?);
        let number = NUMBERS.contains(&column.as_str());
        columns.push(Column::new(name, if number { &int } else { &string }));
    }
    let holds = |row: &Vec<Value>| {
        conditions.iter().all(|c| match &row[c.column] {
            Value::Text(value) => c.values.iter().any(|v| **v == **value) != c.negated,
            _ => false,
        })
    };
    let rows = rows(of_columns, session)
        .into_iter()
        .filter(holds)
        .map(|row| picked.iter().map(|i| row[*i].clone()).collect())
        .collect();
    Some(Answer::table(columns, rows, "SELECT"))
}
