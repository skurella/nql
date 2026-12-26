//! A session's type catalog, the standard one with its packages' types and the
//! names the configuration gives, and reading a type written as text.

use crate::syntax::names;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use super::error::{session_error, Error};
use super::INPUT;
use crate::package::Package;
use crate::plan::catalog::{Conversion, TypeCatalog};
use crate::plan::dynamic::dynamic;
use crate::stdlib::types::DefaultTypeCatalog;
use crate::syntax::pychar::py_repr_str;
use crate::types::cardinality::Alignment;
use crate::types::element::{FieldDef, Kind, PrimitiveType};
use crate::types::ty::NqlType;
use crate::types::value::{LiteralForm, Value};

pub(super) struct SessionTypes {
    base: DefaultTypeCatalog,
    primitives: Vec<PrimitiveType>,
    aliases: HashMap<String, PrimitiveType>,
    packages: Vec<Arc<dyn Package>>,
    /// By source, the package types its records and links have that their
    /// packages do not declare: a database's enums.
    sources: BTreeMap<String, Vec<PrimitiveType>>,
}

impl SessionTypes {
    pub(super) fn new() -> SessionTypes {
        let base = DefaultTypeCatalog::new();
        SessionTypes {
            primitives: base.primitives().to_vec(),
            base,
            aliases: HashMap::new(),
            packages: Vec::new(),
            sources: BTreeMap::new(),
        }
    }

    pub(super) fn add_package(&mut self, package: Arc<dyn Package>) {
        for ty in package.types() {
            if !self.primitives.contains(&ty) {
                self.primitives.push(ty);
            }
        }
        self.packages.push(package);
    }

    /// Makes the types of the source `name`, of type `ty`, nameable, in place
    /// of those a source of that name brought before.
    pub(super) fn add_source(&mut self, name: &str, ty: &NqlType) {
        let mut found = Vec::new();
        collect(ty, &mut HashSet::new(), &mut found);
        found.retain(|ty| !self.declares(ty));
        self.sources.insert(name.to_string(), found);
    }

    fn package(&self, name: &str) -> Option<&Arc<dyn Package>> {
        self.packages.iter().find(|p| p.manifest().name == name)
    }

    /// Whether `ty` can be named without a source that has it.
    pub(super) fn declares(&self, ty: &PrimitiveType) -> bool {
        let Some(package) = ty.package() else {
            return true;
        };
        let by_text = || self.package(package)?.type_named(ty.name());
        self.primitives.contains(ty) || by_text().as_ref() == Some(ty)
    }

    pub(super) fn add_alias(&mut self, name: &str, ty: PrimitiveType) {
        self.aliases.insert(name.to_string(), ty);
    }
}

impl TypeCatalog for SessionTypes {
    fn primitives(&self) -> &[PrimitiveType] {
        &self.primitives
    }

    fn conversions(&self) -> &[Conversion] {
        self.base.conversions()
    }

    fn literal(&self, form: LiteralForm, value: &Value) -> (NqlType, Value) {
        self.base.literal(form, value)
    }

    fn conversion(&self, source: &PrimitiveType, target: &PrimitiveType) -> Option<Conversion> {
        self.base.conversion(source, target)
    }

    fn implicit_conversion(&self, source: &Kind, target: &Kind) -> Option<Conversion> {
        self.base.implicit_conversion(source, target)
    }

    fn named(&self, name: &str) -> Option<PrimitiveType> {
        if let Some(ty) = self.aliases.get(name) {
            return Some(ty.clone());
        }
        [PrimitiveType::bool(), dynamic()]
            .into_iter()
            .chain(self.primitives.iter().cloned())
            .find(|primitive| primitive.qualified_name() == name)
    }

    fn is_namespace(&self, name: &str) -> bool {
        self.package(name).is_some()
    }

    /// The declared type, else the one the sources bring, else what the
    /// package reads from the text, as `numeric(10,2)`.
    fn qualified(&self, package: &str, name: &str) -> Result<PrimitiveType, String> {
        let written = format!("{package}.{}", names::quoted(name));
        if let Some(ty) = self.named(&written) {
            return Ok(ty);
        }
        let mut found: Vec<(&str, &PrimitiveType)> = Vec::new();
        for (source, types) in &self.sources {
            for ty in types.iter().filter(|ty| ty.qualified_name() == written) {
                if found.iter().all(|(_, other)| *other != ty) {
                    found.push((source, ty));
                }
            }
        }
        match found.as_slice() {
            [(_, ty)] => return Ok((*ty).clone()),
            [(first, _), (second, _), ..] => {
                let shown = |source: &str| match source {
                    INPUT => "the input".to_string(),
                    name => format!("'{name}'"),
                };
                let (first, second) = (shown(first), shown(second));
                return Err(format!(
                    "{written} is a different type in {first} and in {second}"
                ));
            }
            [] => {}
        }
        let owner = self.package(package);
        if let Some(ty) = owner.and_then(|p| p.type_named(name)) {
            return Ok(ty);
        }
        let mut message = format!(
            "no type {} in package {}",
            py_repr_str(name),
            py_repr_str(package)
        );
        if let Some(hint) = owner.and_then(|p| p.source_types()) {
            message = format!("{message}; {hint}");
        }
        Err(message)
    }
}

/// Reads `int`, `list(postgres.numeric(10,2))?`, `struct(a: int, b: text?)`.
pub(super) struct TypeText<'a> {
    pub text: &'a str,
    pub rest: &'a str,
    pub types: &'a SessionTypes,
}

impl<'a> TypeText<'a> {
    fn error(&self, what: &str) -> Error {
        session_error(format!("{what} in the type {:?}", self.text))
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

    fn word(&mut self) -> &'a str {
        self.rest = self.rest.trim_start();
        let end = self
            .rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
            .unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        word
    }

    /// A struct field's name: a word, or any text in backticks.
    fn field_name(&mut self) -> Cow<'a, str> {
        self.rest = self.rest.trim_start();
        match names::quoted_len(self.rest) {
            Some(len) => {
                let (written, rest) = self.rest.split_at(len);
                self.rest = rest;
                names::unquoted(written)
            }
            None => Cow::Borrowed(self.word()),
        }
    }

    pub(super) fn whole(mut self) -> Result<NqlType, Error> {
        let ty = self.ty()?;
        if !self.rest.trim().is_empty() {
            return Err(self.error("unexpected text"));
        }
        Ok(ty)
    }

    fn ty(&mut self) -> Result<NqlType, Error> {
        let name = self.word();
        let mut ty = match name {
            "list" => {
                if !self.eat('(') {
                    return Err(self.error("list without '('"));
                }
                let item = self.ty()?;
                if !self.eat(')') {
                    return Err(self.error("list without ')'"));
                }
                NqlType::list(Alignment::catalog("type"), item, false)
            }
            "struct" => {
                if !self.eat('(') {
                    return Err(self.error("struct without '('"));
                }
                let mut fields = Vec::new();
                while !self.eat(')') {
                    let field = self.field_name();
                    if field.is_empty() || !self.eat(':') {
                        return Err(self.error("a field that is not 'name: type'"));
                    }
                    fields.push(FieldDef::new(&field, self.ty()?));
                    self.eat(',');
                }
                NqlType::structure(fields, false)
            }
            "" => return Err(self.error("no type name")),
            name => NqlType::new(self.primitive(name)?, false),
        };
        if self.eat('?') {
            ty.optional = true;
        }
        Ok(ty)
    }

    /// A primitive by its name: a word, `package.` and a name in backticks,
    /// or a word with parameters its package reads.
    fn primitive(&mut self, name: &str) -> Result<PrimitiveType, Error> {
        if let Some(package) = name.strip_suffix('.') {
            if let Some(len) = names::quoted_len(self.rest) {
                let (written, rest) = self.rest.split_at(len);
                self.rest = rest;
                let local = names::unquoted(written);
                return self.types.qualified(package, &local).map_err(session_error);
            }
        }
        let mut parameters = "";
        if self.rest.starts_with('(') {
            let end = self
                .rest
                .find(')')
                .ok_or_else(|| self.error("'(' without ')'"))?;
            (parameters, self.rest) = self.rest.split_at(end + 1);
        }
        let written = format!("{name}{parameters}");
        if let Some(ty) = self.types.named(&written) {
            return Ok(ty);
        }
        match written.split_once('.') {
            Some((package, local)) => self.types.qualified(package, local).map_err(session_error),
            None => Err(session_error(format!("no type {written:?}"))),
        }
    }
}

/// The primitives of `ty`, its fields and its links.
fn collect(ty: &NqlType, seen: &mut HashSet<usize>, found: &mut Vec<PrimitiveType>) {
    match &ty.kind {
        Kind::Primitive(primitive) => {
            if !found.contains(primitive) {
                found.push(primitive.clone());
            }
        }
        Kind::List(list) => collect(&list.item, seen, found),
        Kind::Struct(record) => {
            for field in &record.fields {
                collect(&field.ty, seen, found);
            }
            let Some(links) = &record.links else {
                return;
            };
            if seen.insert(Arc::as_ptr(links) as usize) {
                for link in links.all() {
                    collect(&link.ty, seen, found);
                }
            }
        }
    }
}
