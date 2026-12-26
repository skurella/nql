//! What there is to query, as text: each root name with its fields, then each
//! record once.

use nql::syntax::names::quoted;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use nql::package::Source;
use nql::session::Session;
use nql::types::element::{Kind, StructType};
use nql::types::ty::NqlType;
use unicode_width::UnicodeWidthStr;

use crate::failure::Result;
use crate::layout::Paint;
use crate::shape::{self, Shape};

/// The widest an unnamed struct is written out in place.
const INLINE: usize = 60;

/// The records named so far, each under its label.
pub struct Records<'a> {
    /// What says which types only a source makes known.
    session: &'a Session,
    labels: HashMap<usize, String>,
    taken: HashMap<String, usize>,
    queue: VecDeque<(String, StructType)>,
    /// The labels given to long unnamed structs, by their members.
    unnamed: HashMap<String, String>,
    /// What a long unnamed struct would be called here.
    hint: String,
}

impl<'a> Records<'a> {
    pub fn new(session: &'a Session) -> Records<'a> {
        Records {
            session,
            labels: HashMap::new(),
            taken: HashMap::new(),
            queue: VecDeque::new(),
            unnamed: HashMap::new(),
            hint: String::new(),
        }
    }

    fn label(&mut self, record: &StructType) -> Option<String> {
        let name = record.name.as_deref()?;
        let key = match &record.links {
            Some(links) => Arc::as_ptr(links) as usize,
            None => Arc::as_ptr(record.name.as_ref()?).cast::<u8>() as usize,
        };
        if let Some(label) = self.labels.get(&key) {
            return Some(label.clone());
        }
        let name = quoted(name);
        let count = self.taken.entry(name.to_string()).or_insert(0);
        *count += 1;
        let label = match count {
            1 => name.to_string(),
            n => format!("{name}#{n}"),
        };
        self.labels.insert(key, label.clone());
        self.queue.push_back((label.clone(), record.clone()));
        Some(label)
    }

    /// An unnamed struct written out; a long one is named and shown once
    /// below, after the name it was found under.
    fn anonymous(&mut self, record: &StructType) -> String {
        let hint = quoted(&self.hint).into_owned();
        let fields: Vec<String> = self
            .members(record)
            .into_iter()
            .map(|(name, _, ty)| format!("{name}: {ty}"))
            .collect();
        let text = format!("{{{}}}", fields.join(", "));
        if text.width() <= INLINE || hint.is_empty() {
            return text;
        }
        if let Some(label) = self.unnamed.get(&text) {
            return label.clone();
        }
        let count = self.taken.entry(hint.clone()).or_insert(0);
        *count += 1;
        let label = match count {
            1 => hint,
            n => format!("{hint}#{n}"),
        };
        self.unnamed.insert(text, label.clone());
        self.queue.push_back((label.clone(), record.clone()));
        label
    }

    /// The fields and links of `record`: name, whether it is a link, type.
    fn members(&mut self, record: &StructType) -> Vec<(String, bool, String)> {
        let mut members: Vec<(String, bool, String)> = record
            .fields
            .iter()
            .map(|field| {
                (
                    quoted(&field.name).into_owned(),
                    false,
                    self.hinted(&field.name, &field.ty),
                )
            })
            .collect();
        for link in record.links.iter().flat_map(|links| links.all()) {
            if record.link(&link.name).is_some() {
                members.push((
                    quoted(&link.name).into_owned(),
                    true,
                    self.hinted(&link.name, &link.ty),
                ));
            }
        }
        members
    }

    /// `ty`, found under `name`.
    pub fn hinted(&mut self, name: &str, ty: &NqlType) -> String {
        let outer = std::mem::replace(&mut self.hint, name.to_string());
        let text = self.ty(ty);
        self.hint = outer;
        text
    }

    pub fn ty(&mut self, ty: &NqlType) -> String {
        let mut text = match &ty.kind {
            // A package's own types go by their names in it; one only the
            // source has is written whole, as a query names it.
            Kind::Primitive(p) if self.session.is_of_a_source(p) => p.qualified_name().to_string(),
            Kind::Primitive(p) => p.name().to_string(),
            Kind::List(list) => format!("list({})", self.ty(&list.item)),
            Kind::Struct(record) => match self.label(record) {
                Some(label) => label,
                None => self.anonymous(record),
            },
        };
        if ty.optional {
            text.push('?');
        }
        text
    }

    /// A record's members, one to a line.
    pub fn block(&mut self, record: &StructType, paint: Paint) -> String {
        let members = self.members(record);
        lines(&members, paint)
    }

    /// The records that were named and not yet shown, with their members.
    pub fn definitions(&mut self, paint: Paint, out: &mut String) {
        while let Some((label, record)) = self.queue.pop_front() {
            out.push('\n');
            out.push_str(&paint.bold(&label));
            out.push('\n');
            let block = self.block(&record, paint);
            out.push_str(&block);
        }
    }
}

fn lines(members: &[(String, bool, String)], paint: Paint) -> String {
    let width = members.iter().map(|m| m.0.width()).max().unwrap_or(0);
    let mut out = String::new();
    for (name, link, ty) in members {
        let pad = " ".repeat(width - name.width());
        let mark = if *link { "→" } else { " " };
        out.push_str(&format!("  {name}{pad}  {} {ty}\n", paint.dim(mark)));
    }
    if members.is_empty() {
        out.push_str("  (no fields)\n");
    }
    out
}

/// The fields seen in a dynamic source's rows.
fn sampled(shape: &Shape, rows: usize, paint: Paint) -> String {
    let element = shape.element();
    if element.fields.is_empty() {
        let seen = format!("  holds {}", shape.describe());
        return format!("{}\n", paint.dim(&seen));
    }
    let note = match shape.objects {
        0 => format!("  fields seen in {rows} rows:"),
        _ => "  fields:".to_string(),
    };
    let width = element
        .fields
        .iter()
        .map(|f| quoted(&f.0).width())
        .max()
        .unwrap_or(0);
    let mut out = format!("{}\n", paint.dim(&note));
    for (name, field) in &element.fields {
        let name = quoted(name);
        let pad = " ".repeat(width - name.width());
        let mut ty = field.describe();
        if ty.width() > 90 {
            ty = ty.chars().take(89).collect::<String>() + "…";
        }
        let missing = element.objects - field.seen;
        let count = match missing {
            0 => String::new(),
            _ => paint.dim(&format!("  (in {} of {})", field.seen, element.objects)),
        };
        out.push_str(&format!("    {name}{pad}  {ty}{count}\n"));
    }
    out
}

/// Names that are one source, as `it` and a file's stem are.
struct Root {
    names: Vec<String>,
    ty: std::result::Result<NqlType, String>,
    source: Option<Source>,
}

fn roots(session: &Session) -> Vec<Root> {
    let mut roots: Vec<Root> = Vec::new();
    for (name, ty) in session.schema().roots {
        let source = session.source(&name);
        let same = source.as_ref().and_then(|source| {
            roots.iter_mut().find(|root| {
                root.source.as_ref().is_some_and(|other| {
                    std::ptr::addr_eq(Arc::as_ptr(&other.reader), Arc::as_ptr(&source.reader))
                })
            })
        });
        match same {
            Some(root) => root.names.push(name),
            None => roots.push(Root {
                names: vec![name],
                ty,
                source,
            }),
        }
    }
    roots
}

/// `names` as a query writes them.
fn written(names: &[String]) -> String {
    let quoted: Vec<_> = names.iter().map(|name| quoted(name)).collect();
    quoted.join(", ")
}

/// What the session has: the roots named in `only`, or where that is empty all.
pub fn describe(session: &Session, only: &[String], paint: Paint) -> Result<String> {
    let mut records = Records::new(session);
    let mut out = String::new();
    let shown = |root: &Root| only.is_empty() || root.names.iter().any(|n| only.contains(n));
    for root in roots(session).into_iter().filter(shown) {
        if !out.is_empty() {
            out.push('\n');
        }
        let names = paint.bold(&written(&root.names));
        match &root.ty {
            // One struct shows its members.
            Ok(ty) if !ty.optional && ty.kind.as_struct().is_some() => {
                let record = ty.kind.as_struct().expect("a struct");
                out.push_str(&format!("{names}\n"));
                out.push_str(&records.block(record, paint));
            }
            Ok(ty) => {
                let name = root.names.last().expect("a name");
                out.push_str(&format!("{names}: {}\n", records.hinted(name, ty)));
                let sample = match &root.source {
                    Some(source) => shape::sample(source),
                    None => Ok(None),
                };
                match sample {
                    Ok(Some((shape, rows))) => out.push_str(&sampled(&shape, rows, paint)),
                    Ok(None) => {}
                    Err(failure) => out.push_str(&format!("  ({})\n", failure.message)),
                }
            }
            Err(error) => out.push_str(&format!("{names}: (error: {error})\n")),
        }
    }
    records.definitions(paint, &mut out);
    Ok(out)
}

/// A type, and the records it names.
pub fn type_text(session: &Session, ty: &NqlType, paint: Paint) -> String {
    let mut records = Records::new(session);
    let mut out = records.hinted("row", ty);
    out.push('\n');
    // The records the type itself names, not all they lead to.
    let named: Vec<(String, StructType)> = records.queue.drain(..).collect();
    for (label, record) in named {
        out.push('\n');
        out.push_str(&paint.bold(&label));
        out.push('\n');
        out.push_str(&records.block(&record, paint));
    }
    out
}
