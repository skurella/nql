//! A session's type catalog, the standard one with its packages' types and the
//! names the configuration gives, and reading a type written as text.

use crate::syntax::names;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use super::error::{session_error, Error};
use crate::package::Package;
use crate::plan::catalog::{Conversion, TypeCatalog};
use crate::plan::dynamic::dynamic;
use crate::stdlib::types::DefaultTypeCatalog;
use crate::types::cardinality::Alignment;
use crate::types::element::{FieldDef, Kind, PrimitiveType};
use crate::types::ty::NqlType;
use crate::types::value::{LiteralForm, Value};

pub(super) struct SessionTypes {
    base: DefaultTypeCatalog,
    primitives: Vec<PrimitiveType>,
    aliases: HashMap<String, PrimitiveType>,
    namespaces: Vec<String>,
}

impl SessionTypes {
    pub(super) fn new() -> SessionTypes {
        let base = DefaultTypeCatalog::new();
        SessionTypes {
            primitives: base.primitives().to_vec(),
            base,
            aliases: HashMap::new(),
            namespaces: Vec::new(),
        }
    }

    pub(super) fn add_package(&mut self, package: &dyn Package) {
        self.namespaces.push(package.manifest().name);
        for ty in package.types() {
            if !self.primitives.contains(&ty) {
                self.primitives.push(ty);
            }
        }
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
        self.namespaces.iter().any(|other| other == name)
    }
}

/// Reads `int`, `list(postgres.numeric(10,2))?`, `struct(a: int, b: text?)`.
pub(super) struct TypeText<'a> {
    pub text: &'a str,
    pub rest: &'a str,
    pub types: &'a SessionTypes,
    pub packages: &'a [Arc<dyn Package>],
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

    /// A primitive by its name, with parameters its package reads.
    fn primitive(&mut self, name: &str) -> Result<PrimitiveType, Error> {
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
        if let Some((package, local)) = written.split_once('.') {
            let found = self
                .packages
                .iter()
                .find(|p| p.manifest().name == package)
                .and_then(|p| p.type_named(local));
            if let Some(ty) = found {
                return Ok(ty);
            }
        }
        Err(session_error(format!("no type {written:?}")))
    }
}
