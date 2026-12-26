//! What clients send on their own, in SQL: the few statements psql, drivers and
//! connection pools need get fixed answers. All of it is tried only on text
//! that is not an NQL query of the session.

use std::sync::Arc;

use nql::package::prelude::{primitive, NqlType, Value};
use nql::session::Session;
use nql::types::element::{Kind, PrimitiveType};

use crate::columns::{Column, Shape};
use crate::protocol::ErrorReply;

pub const SERVER_VERSION: &str = "16.0";

/// What a connection said of itself at startup.
#[derive(Clone, Debug)]
pub struct Client {
    pub user: String,
    pub database: String,
}

/// What a statement does besides giving its answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    None,
    Begin,
    End,
    /// Forgets the prepared statements.
    Discard,
}

/// The answer to one statement.
#[derive(Clone, Debug)]
pub struct Answer {
    /// The rows' columns; None: the statement gives none.
    pub shape: Option<Shape>,
    pub rows: Vec<Value>,
    /// What CommandComplete says.
    pub tag: String,
    pub effect: Effect,
}

impl Answer {
    fn command(tag: &str, effect: Effect) -> Answer {
        Answer {
            shape: None,
            rows: Vec::new(),
            tag: tag.to_string(),
            effect,
        }
    }

    fn table(columns: Vec<Column>, rows: Vec<Vec<Value>>, tag: &str) -> Answer {
        Answer {
            tag: match tag {
                "SELECT" => format!("SELECT {}", rows.len()),
                tag => tag.to_string(),
            },
            shape: Some(Shape::new(columns)),
            rows: rows.into_iter().map(Value::Struct).collect(),
            effect: Effect::None,
        }
    }

    fn value(name: &str, ty: PrimitiveType, value: Value, tag: &str) -> Answer {
        let columns = vec![Column::new(name, &primitive(&ty))];
        Answer::table(columns, vec![vec![value]], tag)
    }

    fn text(name: &str, value: &str, tag: &str) -> Answer {
        Answer::value(name, PrimitiveType::new("text"), text(value), tag)
    }
}

fn text(value: &str) -> Value {
    Value::Text(value.into())
}

/// The settings `SHOW` and `current_setting` know.
fn setting(name: &str) -> Option<&'static str> {
    Some(match name {
        "server_version" => SERVER_VERSION,
        "server_version_num" => "160000",
        "server_encoding" | "client_encoding" => "UTF8",
        "standard_conforming_strings" | "integer_datetimes" => "on",
        "datestyle" => "ISO, MDY",
        "timezone" => "UTC",
        "intervalstyle" => "postgres",
        "transaction_isolation" | "default_transaction_isolation" => "read committed",
        "transaction_read_only" | "default_transaction_read_only" => "on",
        "search_path" => "public",
        "max_identifier_length" => "63",
        "application_name" => "",
        _ => return None,
    })
}

/// The statements that only change the session: each gives its tag.
fn command(words: &[&str]) -> Option<Answer> {
    let answer = |tag| Some(Answer::command(tag, Effect::None));
    match words {
        ["begin", ..] => Some(Answer::command("BEGIN", Effect::Begin)),
        ["start", "transaction", ..] => Some(Answer::command("START TRANSACTION", Effect::Begin)),
        ["commit" | "end"] | ["commit" | "end", "work" | "transaction"] => {
            Some(Answer::command("COMMIT", Effect::End))
        }
        ["rollback", "to", ..] => answer("ROLLBACK"),
        ["rollback" | "abort"] | ["rollback" | "abort", "work" | "transaction"] => {
            Some(Answer::command("ROLLBACK", Effect::End))
        }
        ["savepoint", _] => answer("SAVEPOINT"),
        ["release", ..] => answer("RELEASE"),
        ["set", _, ..] => answer("SET"),
        ["reset", _] => answer("RESET"),
        ["discard", "all"] => Some(Answer::command("DISCARD ALL", Effect::Discard)),
        ["deallocate", ..] => answer("DEALLOCATE"),
        ["close", "all"] => answer("CLOSE CURSOR ALL"),
        ["unlisten", _] => answer("UNLISTEN"),
        _ => None,
    }
}

fn show(words: &[&str]) -> Option<Answer> {
    let name = match words {
        ["show", "transaction", "isolation", "level"] => "transaction_isolation",
        ["show", "time", "zone"] => "timezone",
        ["show", name] => name,
        _ => return None,
    };
    Some(Answer::text(name, setting(name)?, "SHOW"))
}

fn select(statement: &str, client: &Client) -> Option<Answer> {
    let rest = statement
        .strip_prefix("select ")?
        .replace("pg_catalog.", "");
    let text_of = |name: &str, value: &str| Some(Answer::text(name, value, "SELECT"));
    match rest.as_str() {
        "1" => {
            let ty = PrimitiveType::new("int");
            Some(Answer::value("?column?", ty, Value::Int(1), "SELECT"))
        }
        "version()" => {
            let version = concat!("nql-serve ", env!("CARGO_PKG_VERSION"));
            text_of(
                "version",
                &format!("PostgreSQL {SERVER_VERSION} ({version}, speaks NQL)"),
            )
        }
        "current_database()" => text_of("current_database", &client.database),
        "current_schema()" | "current_schema" => text_of("current_schema", "public"),
        "current_user" => text_of("current_user", &client.user),
        "session_user" => text_of("session_user", &client.user),
        other => {
            if other.starts_with("set_config(") {
                return text_of("set_config", "");
            }
            let name = other.strip_prefix("current_setting('")?;
            let name = name.strip_suffix("')")?;
            text_of("current_setting", setting(name)?)
        }
    }
}

/// The words of a statement in lower case, spaces single.
fn normalized(statement: &str) -> String {
    let words: Vec<&str> = statement.split_whitespace().collect();
    words.join(" ").to_ascii_lowercase()
}

/// The answers where all of `query` is statements this server knows.
pub fn answers(query: &str, client: &Client, session: &Session) -> Option<Vec<Answer>> {
    if let Some(answer) = catalog(query, session) {
        return Some(vec![answer]);
    }
    let whole = normalized(query);
    if let Some(answer) = select(&whole, client) {
        return Some(vec![answer]);
    }
    // Several session statements may come in one message.
    let answers: Option<Vec<Answer>> = whole
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|statement| {
            let words: Vec<&str> = statement.split(' ').collect();
            command(&words).or_else(|| show(&words))
        })
        .collect();
    answers.filter(|a| !a.is_empty())
}

/// psql's `\dt`, and `\d` with no name: the names that are lists, as tables.
fn catalog(query: &str, session: &Session) -> Option<Answer> {
    let lower = normalized(query);
    // psycopg asks whether a cursor it could not declare is there to close.
    if lower.starts_with("select 1 from pg_catalog.pg_cursors ") {
        let ty = primitive(&PrimitiveType::new("int"));
        let columns = vec![Column::new("?column?", &ty)];
        return Some(Answer::table(columns, Vec::new(), "SELECT"));
    }
    if !lower.contains("from pg_catalog.pg_class c") || !lower.contains("as \"schema\"") {
        return None;
    }
    let (_, kinds) = lower.split_once("c.relkind in (")?;
    let tables = kinds.split(')').next()?.contains("'r'");
    // `\dt com*` asks for `'^(com.*)$'`.
    let pattern = query
        .split_once("c.relname OPERATOR(pg_catalog.~) '^(")
        .and_then(|(_, rest)| rest.split_once(")$'"))
        .map(|(pattern, _)| pattern);
    let names = if tables {
        table_names(session)
    } else {
        Vec::new()
    };
    let columns = ["Schema", "Name", "Type", "Owner"];
    let text_type = primitive(&PrimitiveType::new("text"));
    let columns = columns.map(|name| Column::new(name, &text_type)).to_vec();
    let rows = names
        .into_iter()
        .filter(|name| pattern.is_none_or(|pattern| matches(pattern, name)))
        .map(|name| vec![text("public"), text(&name), text("table"), text("nql")])
        .collect();
    Some(Answer::table(columns, rows, "SELECT"))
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

/// The session's names whose values are lists, and the lists of each name
/// whose value is one struct, as `shop.customers`. The input's are names by
/// themselves.
pub fn table_names(session: &Session) -> Vec<String> {
    let is_list = |ty: &NqlType| matches!(ty.kind, Kind::List(_));
    let reader = |name: &str| {
        let source = session.source(name)?;
        Some(Arc::as_ptr(&source.reader).cast::<()>())
    };
    // Another name of the input lists nothing again.
    let input = reader("it");
    let mut names = Vec::new();
    for (name, ty) in session.schema().roots {
        let Ok(ty) = ty else { continue };
        match &ty.kind {
            Kind::List(_) => names.push(name),
            Kind::Struct(record) => {
                if name != "it" && input.is_some() && reader(&name) == input {
                    continue;
                }
                let prefix = match name.as_str() {
                    "it" => String::new(),
                    name => format!("{name}."),
                };
                for field in record.fields.iter().filter(|f| is_list(&f.ty)) {
                    names.push(format!("{prefix}{}", field.name));
                }
                for link in record.links.iter().flat_map(|links| links.all()) {
                    if is_list(&link.ty) && record.link(&link.name).is_some() {
                        names.push(format!("{prefix}{}", link.name));
                    }
                }
            }
            _ => {}
        }
    }
    names.sort();
    names
}

/// A query to show as an example.
fn example(session: &Session) -> String {
    match table_names(session).first() {
        Some(name) => format!("{name}[:5]"),
        None => "[1, 2, 3].(it * 2)".to_string(),
    }
}

/// What to say in place of NQL's `error` to a query that is SQL.
pub fn explain(query: &str, error: ErrorReply, session: &Session) -> ErrorReply {
    let lower = normalized(query);
    let mut words = lower.split(' ');
    let first = words.next().unwrap_or("");
    let sql = [
        "select", "insert", "update", "delete", "with", "create", "drop", "alter", "explain",
        "copy", "truncate", "grant", "declare", "fetch", "values", "table", "show",
    ];
    if words.next().is_none() || !sql.contains(&first) {
        return error;
    }
    if lower.contains("pg_catalog.") || lower.contains("information_schema.") {
        let mut reply = ErrorReply::new(
            "0A000",
            "this server has no system catalogs; of them, only psql's \\dt is answered",
        );
        reply.hint = Some("To see a table's columns, query none of its rows: name[:0]".into());
        return reply;
    }
    let mut reply = ErrorReply::new("42601", "this server speaks NQL, not SQL");
    reply.hint = Some(format!("Write an NQL query, such as: {}", example(session)));
    reply.detail = Some(format!("Read as NQL: {}", error.message));
    reply
}
