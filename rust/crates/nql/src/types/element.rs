//! What an NQL type is: a primitive, a struct or a list (`Kind`).

use crate::syntax::names::quoted;
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock};

use super::cardinality::Alignment;
use super::domain::{convert, shown, Domain, Storage};
use super::ty::NqlType;
use super::value::Value;
use crate::package::{LinkDef, Links};

/// A primitive type: `bool` or `type`, which the language declares, a standard
/// one, or a package's. Two primitives are the same exactly when their qualified
/// names and their domains are: two databases may each have an enum `mood`. Opaque:
/// read it through its methods.
#[derive(Clone)]
pub struct PrimitiveType(Arc<PrimitiveDecl>);

/// What a primitive type is: which values it has (`domain`) and how they are
/// held (`storage`).
#[derive(Clone, Debug)]
pub struct PrimitiveDecl {
    /// As a query writes it: `postgres.int4`, with the name in backticks
    /// where a bare word would not do (`` postgres.`numeric(10,2)` ``); `int`
    /// for a standard type.
    qualified: Arc<str>,
    /// Its name in its package, unquoted.
    local: Arc<str>,
    /// The length of the package's name in `qualified`, if it has one.
    package: Option<usize>,
    pub domain: Domain,
    pub storage: Storage,
    /// The type that arithmetic and sums of this one are done in: `int8` for
    /// `int4`. None: this one.
    pub widens_to: Option<PrimitiveType>,
    /// The one form of a text of this type, or None where the text is none of
    /// its values: what an opaque type checks by.
    canonical: Option<fn(&str) -> Option<String>>,
}

/// The names of the primitives the language declares.
pub const BOOL_NAME: &str = "bool";
pub const TYPE_NAME: &str = "type";

/// Names no type catalog may declare.
pub const RESERVED_NAMES: [&str; 5] = [BOOL_NAME, TYPE_NAME, "struct", "list", "dynamic"];

impl PrimitiveType {
    /// A standard type, by its name. A name with no declaration of its own is a
    /// type whose values only its package understands.
    pub fn new(name: &str) -> PrimitiveType {
        let (domain, storage) = match name {
            BOOL_NAME => (Domain::Bool, Storage::Bool),
            TYPE_NAME => (Domain::Type, Storage::Utf8),
            "int" => (Domain::int64(), Storage::Int { bytes: 8 }),
            "float" => (Domain::Float { bits: 64 }, Storage::Float { bytes: 8 }),
            "text" => (Domain::text(), Storage::Utf8),
            "bytes" => (Domain::bytes(), Storage::Bytes),
            "decimal" => (Domain::decimal(), Storage::Decimal { bytes: 16 }),
            "date" => (Domain::Date, Storage::Days),
            "timestamp" => (
                Domain::Timestamp {
                    zoned: true,
                    digits: 9,
                },
                Storage::Instant,
            ),
            "dynamic" => (Domain::Dynamic, Storage::Dynamic),
            other => (Domain::Opaque(Arc::from(other)), Storage::Utf8),
        };
        PrimitiveType(Arc::new(PrimitiveDecl {
            qualified: Arc::from(name),
            local: Arc::from(name),
            package: None,
            domain,
            storage,
            widens_to: None,
            canonical: None,
        }))
    }

    /// A type `name` of the package `package`: `postgres.int4`.
    pub fn of_package(package: &str, name: &str, domain: Domain, storage: Storage) -> Self {
        PrimitiveType(Arc::new(PrimitiveDecl {
            qualified: Arc::from(format!("{package}.{}", quoted(name))),
            local: Arc::from(name),
            package: Some(package.len()),
            domain,
            storage,
            widens_to: None,
            canonical: None,
        }))
    }

    /// This type, whose texts are checked and given one form by `canonical`,
    /// which casts and literals call: `uuid`.
    pub fn with_canonical(self, canonical: fn(&str) -> Option<String>) -> PrimitiveType {
        let mut decl = (*self.0).clone();
        decl.canonical = Some(canonical);
        PrimitiveType(Arc::new(decl))
    }

    /// `value`, a present value of `from`, as a value of this type: what a
    /// cast gives (`domain::convert`), a text in the type's one form.
    pub fn read(&self, value: &Value, from: &Domain) -> Result<Value, String> {
        let converted = convert(value, from, &self.0.domain, self.qualified_name())?;
        let (Some(canonical), Value::Text(text)) = (self.0.canonical, &converted) else {
            return Ok(converted);
        };
        canonical(text)
            .map(|text| Value::Text(text.into()))
            .ok_or_else(|| {
                let found = shown(value, from);
                format!("cannot cast {found} to {}", self.qualified_name())
            })
    }

    /// This type, doing arithmetic and sums in `wider`, which holds all its values.
    pub fn widening_to(self, wider: &PrimitiveType) -> PrimitiveType {
        let mut decl = (*self.0).clone();
        decl.widens_to = Some(wider.clone());
        PrimitiveType(Arc::new(decl))
    }

    /// The `bool` primitive (Python's `BOOL`).
    pub fn bool() -> PrimitiveType {
        PrimitiveType::new(BOOL_NAME)
    }

    /// The `type` primitive (Python's `TYPE`): a value of it is a type.
    pub fn type_() -> PrimitiveType {
        PrimitiveType::new(TYPE_NAME)
    }

    /// As a type is written: `int`, `postgres.int4`.
    pub fn qualified_name(&self) -> &str {
        &self.0.qualified
    }

    /// Its name in its package: `int4`.
    pub fn name(&self) -> &str {
        &self.0.local
    }

    /// The package that declares it; None for a standard type.
    pub fn package(&self) -> Option<&str> {
        self.0.package.map(|length| &self.0.qualified[..length])
    }

    pub fn domain(&self) -> &Domain {
        &self.0.domain
    }

    pub fn storage(&self) -> &Storage {
        &self.0.storage
    }

    /// The type that arithmetic and sums of this one are done in: the one it
    /// declares, else itself, except that 32-bit floats are done in `float`.
    pub fn widest(&self) -> &PrimitiveType {
        static FLOAT: OnceLock<PrimitiveType> = OnceLock::new();
        match (&self.0.widens_to, &self.0.domain) {
            (Some(wider), _) => wider,
            (None, Domain::Float { bits: 32 }) => FLOAT.get_or_init(|| PrimitiveType::new("float")),
            (None, _) => self,
        }
    }

    pub fn is_bool(&self) -> bool {
        &*self.0.qualified == BOOL_NAME
    }

    pub fn is_type(&self) -> bool {
        &*self.0.qualified == TYPE_NAME
    }
}

impl fmt::Debug for PrimitiveType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.qualified)
    }
}

impl PartialEq for PrimitiveType {
    fn eq(&self, other: &PrimitiveType) -> bool {
        self.0.qualified == other.0.qualified && self.0.domain == other.0.domain
    }
}

impl Eq for PrimitiveType {}

impl Hash for PrimitiveType {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.qualified.hash(state);
    }
}

impl PartialOrd for PrimitiveType {
    fn partial_cmp(&self, other: &PrimitiveType) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PrimitiveType {
    fn cmp(&self, other: &PrimitiveType) -> Ordering {
        self.0.qualified.cmp(&other.0.qualified)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldDef {
    pub name: String,
    pub ty: NqlType,
}

impl FieldDef {
    pub fn new(name: &str, ty: NqlType) -> FieldDef {
        FieldDef {
            name: name.to_string(),
            ty,
        }
    }
}

/// A struct type. Its values hold `fields`, in order. A package's record also
/// has a name, for display, and links, fields that are read only where a query
/// names them; two struct types are the same when their fields are.
#[derive(Clone, Debug)]
pub struct StructType {
    pub fields: Vec<FieldDef>,
    pub name: Option<Arc<str>>,
    pub links: Option<Arc<Links>>,
}

impl PartialEq for StructType {
    fn eq(&self, other: &StructType) -> bool {
        self.fields == other.fields
    }
}

impl StructType {
    pub fn new(fields: Vec<FieldDef>) -> StructType {
        StructType {
            fields,
            name: None,
            links: None,
        }
    }

    /// A package's record (`package::record`).
    pub fn named(name: &str, fields: Vec<FieldDef>, links: Arc<Links>) -> StructType {
        StructType {
            fields,
            name: Some(Arc::from(name)),
            links: Some(links),
        }
    }

    /// Whether both have the links of one record.
    pub fn shares_links(&self, other: &StructType) -> bool {
        match (&self.links, &other.links) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// This struct type with other fields, the same record still.
    pub fn with_fields(&self, fields: Vec<FieldDef>) -> StructType {
        StructType {
            fields,
            name: self.name.clone(),
            links: self.links.clone(),
        }
    }

    /// The link called `name`, if the fields it is read with are all there.
    pub fn link(&self, name: &str) -> Option<Arc<LinkDef>> {
        let link = self.links.as_ref()?.get(name)?;
        link.on.iter().all(|on| self.has_field(on)).then_some(link)
    }

    pub fn has_field(&self, name: &str) -> bool {
        self.fields.iter().any(|f| f.name == name)
    }

    /// The field called `name`, or None.
    pub fn field(&self, name: &str) -> Option<&FieldDef> {
        self.fields.iter().find(|f| f.name == name)
    }

    /// The position of the field called `name`, or None.
    pub fn field_index(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|f| f.name == name)
    }

    /// The field called `name`, which must exist (Python's `get_field`
    /// raises `KeyError`).
    pub fn get_field(&self, name: &str) -> &FieldDef {
        self.field(name)
            .unwrap_or_else(|| panic!("no field {name:?}"))
    }
}

/// A list: the alignment of its lists (docs/implementation/alignments.md), and
/// the type of each item it holds.
#[derive(Clone, Debug, PartialEq)]
pub struct ListType {
    pub alignment: Alignment,
    pub item: Box<NqlType>,
}

impl ListType {
    pub fn new(alignment: Alignment, item: NqlType) -> ListType {
        ListType {
            alignment,
            item: Box::new(item),
        }
    }
}

/// What a type is, apart from whether it may be null.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Primitive(PrimitiveType),
    Struct(StructType),
    List(ListType),
}

impl Kind {
    pub fn primitive(name: &str) -> Kind {
        Kind::Primitive(PrimitiveType::new(name))
    }

    pub fn bool() -> Kind {
        Kind::Primitive(PrimitiveType::bool())
    }

    pub fn as_struct(&self) -> Option<&StructType> {
        match self {
            Kind::Struct(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_primitive(&self) -> Option<&PrimitiveType> {
        match self {
            Kind::Primitive(p) => Some(p),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&ListType> {
        match self {
            Kind::List(l) => Some(l),
            _ => None,
        }
    }

    /// Whether this is the primitive `p`.
    pub fn is_primitive(&self, p: &PrimitiveType) -> bool {
        self.as_primitive() == Some(p)
    }
}

impl From<PrimitiveType> for Kind {
    fn from(p: PrimitiveType) -> Kind {
        Kind::Primitive(p)
    }
}

impl From<StructType> for Kind {
    fn from(s: StructType) -> Kind {
        Kind::Struct(s)
    }
}

impl Domain {
    pub fn int64() -> Domain {
        Domain::Integer {
            min: i64::MIN.into(),
            max: i64::MAX.into(),
        }
    }

    pub fn text() -> Domain {
        Domain::Text { max_chars: None }
    }

    pub fn bytes() -> Domain {
        Domain::Bytes { max_len: None }
    }

    /// Any number that a `Decimal` holds.
    pub fn decimal() -> Domain {
        Domain::Decimal {
            precision: None,
            scale: None,
        }
    }
}
