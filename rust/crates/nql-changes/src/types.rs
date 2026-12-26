//! A type as a log writes it: as a query does, a field's or a type's name that
//! is no word quoted. An enum is followed by its texts, `postgres.mood["a","b"]`,
//! and a type whose values only its package reads by `{}`, since a reader may
//! not know either: only one database has them.

use nql::package::prelude::*;
use nql::package::Result;
use nql::syntax::names::unquoted;
use nql::types::element::Kind;
use nql::types::value::{TypeKind, TypeValue};
use nql_json::raw::{self, Raw};
use nql_json::write_string;

/// Reads a primitive type by the name a query writes.
pub(crate) type Named<'a> = dyn Fn(&str) -> Result<NqlType> + 'a;

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

pub(crate) fn write(ty: &NqlType) -> String {
    let mut out = String::new();
    write_into(&mut out, ty);
    out
}

fn write_into(out: &mut String, ty: &NqlType) {
    match &ty.kind {
        Kind::Primitive(p) => {
            match is_plain(p.qualified_name()) {
                true => out.push_str(p.qualified_name()),
                false => write_string(out, p.qualified_name()),
            }
            if matches!(p.domain(), Domain::Opaque(_)) && p.package().is_some() {
                out.push_str("{}");
            }
            if let Domain::OneOf(texts) = p.domain() {
                out.push('[');
                for (index, text) in texts.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    write_string(out, text);
                }
                out.push(']');
            }
        }
        Kind::List(list) => {
            out.push_str("list(");
            write_into(out, &list.item);
            out.push(')');
        }
        Kind::Struct(record) => {
            out.push_str("struct(");
            for (index, field) in record.fields.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                match !field.name.is_empty() && field.name.chars().all(is_word) {
                    true => out.push_str(&field.name),
                    false => write_string(out, &field.name),
                }
                out.push_str(": ");
                write_into(out, &field.ty);
            }
            out.push(')');
        }
    }
    if ty.optional {
        out.push('?');
    }
}

/// The type `text` writes, its primitive types read by `named`.
pub(crate) fn read(text: &str, named: &Named) -> Result<NqlType> {
    let mut cursor = Cursor {
        whole: text,
        rest: text,
    };
    let ty = cursor.ty(named)?;
    if !cursor.rest.trim().is_empty() {
        return Err(cursor.error());
    }
    Ok(ty)
}

/// The type a type value writes.
pub(crate) fn of_value(t: &TypeValue) -> NqlType {
    let ty = match &t.kind {
        TypeKind::Primitive(p) => primitive(p),
        TypeKind::List(item) => list(of_value(item)),
        TypeKind::Struct(fields) => {
            let fields = fields.iter().map(|(name, ty)| field(name, of_value(ty)));
            NqlType::structure(fields.collect(), false)
        }
    };
    NqlType {
        kind: ty.kind,
        optional: t.optional,
    }
}

/// Whether a type's name reads back as it is: words and dots, perhaps with
/// parameters, and not `list` or `struct`.
fn is_plain(name: &str) -> bool {
    let (base, parameters) = match name.find('(') {
        Some(at) => name.split_at(at),
        None => (name, ""),
    };
    let closed = parameters.is_empty() || parameters.find(')') == Some(parameters.len() - 1);
    let words = base.chars().all(|c| is_word(c) || c == '.');
    closed && words && !matches!(base, "" | "list" | "struct")
}

/// `ty` as a type that is a value.
pub(crate) fn type_value(ty: &NqlType) -> TypeValue {
    let kind = match &ty.kind {
        Kind::Primitive(p) => TypeKind::Primitive(p.clone()),
        Kind::List(list) => TypeKind::List(type_value(&list.item).into()),
        Kind::Struct(record) => TypeKind::Struct(
            record
                .fields
                .iter()
                .map(|field| (field.name.as_str().into(), type_value(&field.ty)))
                .collect(),
        ),
    };
    TypeValue {
        kind,
        optional: ty.optional,
    }
}

struct Cursor<'a> {
    whole: &'a str,
    rest: &'a str,
}

impl<'a> Cursor<'a> {
    fn error(&self) -> PackageError {
        PackageError::new(format!("not a type: {:?}", self.whole))
    }

    fn eat(&mut self, token: char) -> bool {
        self.rest = self.rest.trim_start();
        match self.rest.strip_prefix(token) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn expect(&mut self, token: char) -> Result<()> {
        match self.eat(token) {
            true => Ok(()),
            false => Err(self.error()),
        }
    }

    fn word(&mut self, dotted: bool) -> &'a str {
        self.rest = self.rest.trim_start();
        let end = self
            .rest
            .find(|c: char| !(is_word(c) || (dotted && c == '.')))
            .unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        word
    }

    /// The length of the text up to the `close` that ends what starts here,
    /// strings passed over.
    fn bracket(&self, close: char) -> Result<usize> {
        let (mut quoted, mut escaped) = (false, false);
        for (at, c) in self.rest.char_indices() {
            match c {
                _ if escaped => escaped = false,
                '\\' if quoted => escaped = true,
                '"' => quoted = !quoted,
                _ if c == close && !quoted => return Ok(at + 1),
                _ => {}
            }
        }
        Err(self.error())
    }

    fn take(&mut self, length: usize) -> &'a str {
        let (taken, rest) = self.rest.split_at(length);
        self.rest = rest;
        taken
    }

    fn field_name(&mut self) -> Result<String> {
        self.rest = self.rest.trim_start();
        if !self.rest.starts_with('"') {
            let word = self.word(false);
            return match word.is_empty() {
                true => Err(self.error()),
                false => Ok(word.to_string()),
            };
        }
        self.quoted()
    }

    /// The string that starts here.
    fn quoted(&mut self) -> Result<String> {
        // Past the opening quote, up to the closing one.
        let opening = self.take(1);
        debug_assert_eq!(opening, "\"");
        let mut escaped = false;
        let end = self.rest.char_indices().find_map(|(at, c)| match c {
            _ if escaped => {
                escaped = false;
                None
            }
            '\\' => {
                escaped = true;
                None
            }
            '"' => Some(at),
            _ => None,
        });
        let end = end.ok_or_else(|| self.error())?;
        let quoted = format!("\"{}", self.take(end + 1));
        match raw::parse(&quoted, "a field name", 1) {
            Ok(Raw::String(name)) => Ok(name),
            _ => Err(self.error()),
        }
    }

    fn ty(&mut self, named: &Named) -> Result<NqlType> {
        self.rest = self.rest.trim_start();
        let quoted = self.rest.starts_with('"');
        let name = match quoted {
            true => "",
            false => self.word(true),
        };
        let mut ty = match name {
            "list" => {
                self.expect('(')?;
                let item = self.ty(named)?;
                self.expect(')')?;
                list(item)
            }
            "struct" => {
                self.expect('(')?;
                let mut fields = Vec::new();
                while !self.eat(')') {
                    let field_name = self.field_name()?;
                    self.expect(':')?;
                    fields.push(field(&field_name, self.ty(named)?));
                    self.eat(',');
                }
                NqlType::structure(fields, false)
            }
            "" if quoted => {
                let name = self.quoted()?;
                self.primitive(&name, named)?
            }
            "" => return Err(self.error()),
            name => self.primitive(name, named)?,
        };
        if self.eat('?') {
            ty.optional = true;
        }
        Ok(ty)
    }

    fn primitive(&mut self, name: &str, named: &Named) -> Result<NqlType> {
        let mut written = name.to_string();
        if self.rest.starts_with('(') {
            let length = self.bracket(')')?;
            written.push_str(self.take(length));
        }
        if let Some(rest) = self.rest.strip_prefix("{}") {
            self.rest = rest;
            return match named(&written) {
                Ok(ty) => Ok(ty),
                Err(_) => self.of_package(&written, |local| Domain::Opaque(local.into())),
            };
        }
        if !self.rest.starts_with('[') {
            return named(&written);
        }
        // An enum.
        let length = self.bracket(']')?;
        let texts = match raw::parse(self.take(length), "an enum", 1) {
            Ok(Raw::Array(texts)) => texts,
            _ => return Err(self.error()),
        };
        let texts = texts.into_iter().map(|text| match text {
            Raw::String(text) => Ok(text.into()),
            _ => Err(self.error()),
        });
        let domain = Domain::OneOf(texts.collect::<Result<Vec<_>>>()?.into());
        self.of_package(&written, |_| domain)
    }

    /// The type `package.local` of texts.
    fn of_package(&self, written: &str, domain: impl FnOnce(&str) -> Domain) -> Result<NqlType> {
        let (package, local) = written.split_once('.').ok_or_else(|| self.error())?;
        // The name is written as a query writes it, perhaps in backticks.
        let local = unquoted(local);
        let ty = PrimitiveType::of_package(package, &local, domain(&local), Storage::Utf8);
        Ok(primitive(&ty))
    }
}
