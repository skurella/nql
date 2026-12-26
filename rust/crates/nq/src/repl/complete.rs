//! Completion at the prompt: names, fields after a dot, and functions.

use nql::plan::dynamic::is_dynamic;
use nql::types::element::Kind;
use nql::types::ty::element_of;

use crate::shape;
use crate::workspace::Workspace;

const COMMANDS: [&str; 8] = [
    ":explain", ":help", ":let", ":open", ":quit", ":schema", ":to", ":type",
];

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The brackets of `text` not closed: each with its byte offset. Texts and
/// comments are skipped; an open text is last, as `"`.
fn open_brackets(text: &str) -> Vec<(char, usize)> {
    let mut open: Vec<(char, usize)> = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '(' | '[' | '{' => open.push((c, at)),
            ')' | ']' | '}' => {
                open.pop();
            }
            '"' => {
                let mut escaped = false;
                let closed = chars.any(|(_, c)| {
                    let end = c == '"' && !escaped;
                    escaped = c == '\\' && !escaped;
                    end || c == '\n'
                });
                if !closed {
                    open.push(('"', at));
                }
            }
            '-' if chars.peek().is_some_and(|(_, c)| *c == '-') => {
                for (_, c) in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    open
}

/// The innermost bracket or text left open, and its column.
pub fn open_at(text: &str) -> Option<(char, usize)> {
    let (bracket, at) = *open_brackets(text).last()?;
    Some((bracket, text[..at].chars().count() + 1))
}

/// The path that ends `text`, with its steps and brackets: `a.b[c].d`.
fn chain(text: &str) -> &str {
    let mut depth = 0usize;
    let mut start = text.len();
    for (at, c) in text.char_indices().rev() {
        let part = match c {
            ')' | ']' | '}' => {
                depth += 1;
                true
            }
            '(' | '[' | '{' if depth > 0 => {
                depth -= 1;
                true
            }
            '(' | '[' | '{' => false,
            _ => depth > 0 || is_word(c) || c == '.',
        };
        if !part {
            break;
        }
        start = at;
    }
    text[start..].trim_matches('.')
}

/// The first argument of a call whose opening bracket ends `text`'s part.
fn first_argument(inside: &str) -> &str {
    let mut depth = 0usize;
    for (at, c) in inside.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => return inside[..at].trim(),
            _ => {}
        }
    }
    inside.trim()
}

/// The paths whose elements the point after `before` is inside, outermost
/// first.
fn contexts(before: &str) -> Vec<String> {
    let open = open_brackets(before);
    let mut contexts = Vec::new();
    for (index, (bracket, at)) in open.iter().enumerate() {
        let head = before[..*at].trim_end();
        match bracket {
            '[' => contexts.push(chain(head).to_string()),
            // `x.{` and `x.(`.
            '{' | '(' if head.ends_with('.') => contexts.push(chain(head).to_string()),
            // A function's argument such as `group(x, by: {`: the call's first.
            '{' if head.ends_with(':') => {
                if let Some((_, call)) = open[..index].iter().rev().find(|o| o.0 == '(') {
                    contexts.push(first_argument(&before[call + 1..*at]).to_string());
                }
            }
            _ => {}
        }
    }
    contexts.retain(|c| !c.is_empty());
    contexts
}

/// The names the elements of `expression` have.
fn fields(workspace: &mut Workspace, expression: &str) -> Option<Vec<String>> {
    let prepared = workspace.prepare(expression).ok()?;
    let ty = prepared.ty();
    if is_dynamic(ty) {
        // The fields seen in the first batch.
        let mut shape = shape::Shape::default();
        let rows = prepared.batches().next()?.ok()?;
        rows.iter().take(1000).for_each(|row| shape.add(row));
        let fields = &shape.element().fields;
        return Some(fields.iter().map(|(name, _)| name.clone()).collect());
    }
    let Kind::Struct(record) = &element_of(ty).kind else {
        return None;
    };
    let links = record.links.iter().flat_map(|links| links.all());
    Some(
        record
            .fields
            .iter()
            .map(|field| field.name.clone())
            .chain(links.map(|link| link.name.clone()))
            .collect(),
    )
}

/// The fields after `path` inside `contexts`: as deep as that types, and else
/// from the root.
fn fields_in(workspace: &mut Workspace, contexts: &[String], path: &str) -> Vec<String> {
    let mut parts: Vec<&str> = contexts.iter().map(String::as_str).collect();
    if !path.is_empty() {
        parts.push(path);
    }
    for from in 0..parts.len() {
        let expression = parts[from..].join(".");
        if let Some(found) = fields(workspace, &expression) {
            return found;
        }
    }
    Vec::new()
}

/// The word at `pos` of `line`, and what it may become.
pub fn complete(workspace: &mut Workspace, line: &str, pos: usize) -> (usize, Vec<String>) {
    let before = &line[..pos];
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(pos, |(at, _)| at);
    let word = &before[start..];
    if before.starts_with(':') && !before.contains(char::is_whitespace) {
        let found = COMMANDS.iter().filter(|c| c.starts_with(before));
        return (0, found.map(|c| c.to_string()).collect());
    }
    let head = &before[..start];
    let contexts = contexts(head);
    let mut found: Vec<String> = if let Some(path) = head.strip_suffix('.') {
        let path = chain(path);
        match path {
            "" => Vec::new(),
            "it" if !contexts.is_empty() => fields_in(workspace, &contexts, ""),
            _ => fields_in(workspace, &contexts, path),
        }
    } else {
        let mut names = match contexts.is_empty() {
            true => Vec::new(),
            false => fields_in(workspace, &contexts, ""),
        };
        names.extend(workspace.names());
        names.extend(workspace.input_fields());
        // Functions only once something is typed: there are many.
        if !word.is_empty() {
            let functions = workspace.session.functions().functions.keys();
            let callable = functions.filter(|f| f.starts_with(is_word));
            names.extend(callable.map(|f| format!("{f}(")));
        }
        names
    };
    found.retain(|name| name.starts_with(word));
    found.sort();
    found.dedup();
    (start, found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_brackets_are_found_outside_texts_and_comments() {
        assert_eq!(open_at("a.{b: \"}\" -- }\n"), Some(('{', 3)));
        assert_eq!(open_at("count(a[x = \"(\"])"), None);
        assert_eq!(open_at("a[n = \"x"), Some(('"', 7)));
    }

    #[test]
    fn the_context_of_a_point_is_the_paths_it_is_inside() {
        let none: Vec<String> = Vec::new();
        assert_eq!(contexts("customers"), none);
        assert_eq!(contexts("customers.{n: count("), ["customers"]);
        assert_eq!(contexts("a.{o: orders[x = 1].{"), ["a", "orders[x = 1]"]);
        assert_eq!(contexts("group(shop.orders, by: {"), ["shop.orders"]);
        assert_eq!(chain("x = flatten(a.b).c"), "flatten(a.b).c");
    }
}
