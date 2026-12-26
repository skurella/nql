//! Values as a tree of text, and its layout as JSON: whatever fits in the
//! width is on one line, the same on a terminal and in a pipe.

use nql::package::prelude::*;
use nql::plan::dynamic::dynamic_type;
use nql::types::element::Kind;
use nql_json::{to_json, Style};
use unicode_width::UnicodeWidthStr;

pub const WIDTH: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Atom {
    Null,
    Bool,
    Number,
    Text,
}

#[derive(Clone, Debug)]
pub enum Node {
    /// JSON text.
    Atom(String, Atom),
    List(Vec<Node>),
    Object(Vec<(String, Node)>),
}

/// The tree of `value`, of type `ty`.
pub fn tree(ty: &NqlType, value: &Value) -> Node {
    match value {
        Value::Null => Node::Atom("null".into(), Atom::Null),
        Value::List(items) => {
            let inner;
            let item = match &ty.kind {
                Kind::List(list) => &*list.item,
                _ => {
                    inner = dynamic_type(true);
                    &inner
                }
            };
            Node::List(items.iter().map(|v| tree(item, v)).collect())
        }
        Value::Struct(values) => {
            let fields = ty.kind.as_struct().map_or(&[][..], |r| &r.fields);
            Node::Object(
                fields
                    .iter()
                    .zip(values)
                    .map(|(field, v)| (field.name.clone(), tree(&field.ty, v)))
                    .collect(),
            )
        }
        Value::Object(object) => {
            let ty = dynamic_type(true);
            Node::Object(
                object
                    .iter()
                    .map(|(key, v)| (key.to_string(), tree(&ty, v)))
                    .collect(),
            )
        }
        Value::Error(message) => Node::Object(vec![(
            "error".into(),
            Node::Atom(string(message), Atom::Text),
        )]),
        scalar => {
            let text = to_json(ty, scalar, Style::Compact);
            let atom = match text.as_bytes().first() {
                Some(b'"') => Atom::Text,
                Some(b't' | b'f') => Atom::Bool,
                Some(b'n') => Atom::Null,
                _ => Atom::Number,
            };
            Node::Atom(text, atom)
        }
    }
}

/// `text` as a JSON string.
pub fn string(text: &str) -> String {
    serde_json::Value::String(text.to_string()).to_string()
}

/// ANSI colours, or none.
#[derive(Clone, Copy, Debug)]
pub struct Paint(pub bool);

impl Paint {
    pub fn paint(self, code: &str, text: &str) -> String {
        match self.0 {
            true => format!("\x1b[{code}m{text}\x1b[0m"),
            false => text.to_string(),
        }
    }

    pub fn bold(self, text: &str) -> String {
        self.paint("1", text)
    }

    pub fn dim(self, text: &str) -> String {
        self.paint("2", text)
    }

    fn atom(self, kind: Atom, text: &str) -> String {
        let code = match kind {
            Atom::Null => "2",
            Atom::Bool => "33",
            Atom::Number => "36",
            Atom::Text => "32",
        };
        self.paint(code, text)
    }

    fn key(self, key: &str) -> String {
        self.paint("34;1", &string(key))
    }
}

/// The width of `node` on one line; stops counting past `limit`.
pub fn flat_width(node: &Node, limit: usize) -> usize {
    match node {
        Node::Atom(text, _) => text.width(),
        Node::List(items) => {
            let mut width = 2;
            for (i, item) in items.iter().enumerate() {
                width += usize::from(i > 0) * 2;
                width += flat_width(item, limit);
                if width > limit {
                    break;
                }
            }
            width
        }
        Node::Object(fields) => {
            let mut width = 2;
            for (i, (key, item)) in fields.iter().enumerate() {
                width += usize::from(i > 0) * 2;
                width += string(key).width() + 2 + flat_width(item, limit);
                if width > limit {
                    break;
                }
            }
            width
        }
    }
}

fn flat(node: &Node, paint: Paint, out: &mut String) {
    match node {
        Node::Atom(text, kind) => out.push_str(&paint.atom(*kind, text)),
        Node::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                flat(item, paint, out);
            }
            out.push(']');
        }
        Node::Object(fields) => {
            out.push('{');
            for (i, (key, item)) in fields.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&paint.key(key));
                out.push_str(": ");
                flat(item, paint, out);
            }
            out.push('}');
        }
    }
}

/// Appends `node`, whose line already holds `used` columns and takes `after`
/// more behind it (a comma), indented by `indent` where it breaks.
pub fn render(
    node: &Node,
    paint: Paint,
    indent: usize,
    used: usize,
    after: usize,
    out: &mut String,
) {
    let room = WIDTH.saturating_sub(used + after);
    let (open, close, length) = match node {
        Node::Atom(..) => return flat(node, paint, out),
        Node::List(items) => ('[', ']', items.len()),
        Node::Object(fields) => ('{', '}', fields.len()),
    };
    if length == 0 || flat_width(node, room) <= room {
        return flat(node, paint, out);
    }
    let inner = indent + 2;
    out.push(open);
    let child = |index: usize, key: Option<&str>, item: &Node, out: &mut String| {
        if index > 0 {
            out.push(',');
        }
        out.push('\n');
        out.extend(std::iter::repeat_n(' ', inner));
        let mut used = inner;
        if let Some(key) = key {
            out.push_str(&paint.key(key));
            out.push_str(": ");
            used += string(key).width() + 2;
        }
        render(
            item,
            paint,
            inner,
            used,
            usize::from(index + 1 < length),
            out,
        );
    };
    match node {
        Node::List(items) => {
            for (i, item) in items.iter().enumerate() {
                child(i, None, item, out);
            }
        }
        Node::Object(fields) => {
            for (i, (key, item)) in fields.iter().enumerate() {
                child(i, Some(key), item, out);
            }
        }
        Node::Atom(..) => unreachable!("returned above"),
    }
    out.push('\n');
    out.extend(std::iter::repeat_n(' ', indent));
    out.push(close);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(n: i64) -> Node {
        Node::Atom(n.to_string(), Atom::Number)
    }

    fn text(node: &Node) -> String {
        let mut out = String::new();
        render(node, Paint(false), 0, 0, 0, &mut out);
        out
    }

    #[test]
    fn what_fits_is_on_one_line() {
        let node = Node::Object(vec![("a".into(), Node::List(vec![number(1), number(2)]))]);
        assert_eq!(text(&node), "{\"a\": [1, 2]}");
        assert_eq!(text(&Node::List(Vec::new())), "[]");
    }

    #[test]
    fn what_does_not_fit_breaks_only_as_far_as_needed() {
        let row = Node::Object(vec![("n".into(), number(1))]);
        let node = Node::List(vec![row; 11]);
        let expected = format!("[\n{}\n]", vec!["  {\"n\": 1}"; 11].join(",\n"));
        assert_eq!(text(&node), expected);
    }
}
