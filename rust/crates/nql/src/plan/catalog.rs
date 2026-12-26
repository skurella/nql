//! The schema catalog (names with their types and values) and the type
//! catalog (primitives, conversions, literals).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::package::Source;
use crate::plan::derive::implicitly;
use crate::plan::dynamic::dynamic;
use crate::syntax::ast::Expression;
use crate::syntax::names::quoted;
use crate::syntax::pychar::py_repr_str;
use crate::types::domain::Domain;
use crate::types::domain::{relation, Relation};
use crate::types::element::{Kind, PrimitiveType, RESERVED_NAMES};
use crate::types::ty::NqlType;
use crate::types::value::{LiteralForm, Value};

/// A conversion's implementation: converts one value that is present and
/// not an error value; `Err` gives an error value.
pub type ConversionKernel = fn(&Value) -> Result<Value, String>;

/// The declaration that a value of `source` can become a value of `target`.
/// `implicit` says whether the LQP builder may insert it as an implicit cast;
/// otherwise only an explicit cast uses it.
/// `declared` is its implementation; None where it follows from the two
/// domains (`types::domain::convert`).
#[derive(Clone, Debug)]
pub struct Conversion {
    pub source: PrimitiveType,
    pub target: PrimitiveType,
    pub implicit: bool,
    pub declared: Option<ConversionKernel>,
}

impl Conversion {
    /// Whether a later value never gives an earlier result: between numbers,
    /// and between dates and timestamps, which are all read in UTC.
    pub fn monotone(&self) -> bool {
        let number = |domain: &Domain| {
            matches!(
                domain,
                Domain::Integer { .. } | Domain::Decimal { .. } | Domain::Float { .. }
            )
        };
        let time = |domain: &Domain| matches!(domain, Domain::Date | Domain::Timestamp { .. });
        let (from, to) = (self.source.domain(), self.target.domain());
        match number(from) {
            true => number(to),
            false => time(from) && time(to),
        }
    }

    pub fn new(
        source: PrimitiveType,
        target: PrimitiveType,
        implicit: bool,
        apply: ConversionKernel,
    ) -> Conversion {
        assert!(
            source != target,
            "a conversion of {} to itself",
            source.name()
        );
        Conversion {
            source,
            target,
            implicit,
            declared: Some(apply),
        }
    }

    /// The conversion that follows from the domains, or None where there is
    /// none.
    pub fn derived(source: &PrimitiveType, target: &PrimitiveType) -> Option<Conversion> {
        if source == target {
            return None;
        }
        if relation(source.domain(), target.domain()) == Relation::Never {
            return None;
        }
        Some(Conversion {
            source: source.clone(),
            target: target.clone(),
            implicit: implicitly(source, target),
            declared: None,
        })
    }

    /// Converts one value that is present and not an error value.
    pub fn apply(&self, value: &Value) -> Result<Value, String> {
        match self.declared {
            Some(apply) => apply(value),
            None => self.target.read(value, self.source.domain()),
        }
    }
}

/// The primitives a query's values can have besides `bool` and `type`, the conversions
/// between primitives, and the type and value of each literal form: `3`,
/// `3.0` (also `.5`, `1e3`) and `"three"`. Each type catalog says by `literal`
/// what its literals are.
pub trait TypeCatalog: Send + Sync {
    fn primitives(&self) -> &[PrimitiveType];

    fn conversions(&self) -> &[Conversion];

    /// The type and value of a literal written in `form` (`Int`, `Float` or
    /// `Text`; a `bool` literal is the language's), whose value the parser
    /// read.
    fn literal(&self, form: LiteralForm, value: &Value) -> (NqlType, Value);

    /// The type a query writes as `name`: `int`, `postgres.int4`, or a name a
    /// session gave one.
    fn named(&self, name: &str) -> Option<PrimitiveType> {
        [PrimitiveType::bool(), dynamic()]
            .into_iter()
            .chain(self.primitives().iter().cloned())
            .find(|primitive| primitive.qualified_name() == name)
    }

    /// The type a query writes as `package.name`, or what to say where there
    /// is none.
    fn qualified(&self, package: &str, name: &str) -> Result<PrimitiveType, String> {
        self.named(&format!("{package}.{}", quoted(name)))
            .ok_or_else(|| {
                let (name, package) = (py_repr_str(name), py_repr_str(package));
                format!("no type {name} in package {package}")
            })
    }

    /// Whether `name` is a package whose types are written `name.type`.
    fn is_namespace(&self, name: &str) -> bool {
        self.primitives()
            .iter()
            .any(|primitive| primitive.package() == Some(name))
    }

    /// The conversion from `source` to `target`, implicit or not: the declared
    /// one, else the one that follows from their domains.
    fn conversion(&self, source: &PrimitiveType, target: &PrimitiveType) -> Option<Conversion> {
        self.conversions()
            .iter()
            .find(|c| &c.source == source && &c.target == target)
            .cloned()
            .or_else(|| Conversion::derived(source, target))
    }

    /// The implicit conversion from `source` to `target`: None also
    /// where either is a struct, since conversions are between primitives.
    fn implicit_conversion(&self, source: &Kind, target: &Kind) -> Option<Conversion> {
        let (Some(source), Some(target)) = (source.as_primitive(), target.as_primitive()) else {
            return None;
        };
        self.conversion(source, target).filter(|c| c.implicit)
    }
}

/// The checks of a type catalog's construction (Python's `__post_init__`):
/// primitives are unique and not reserved, and each conversion is between
/// declared primitives (`bool` included) and declared once.
pub fn check_type_catalog(catalog: &dyn TypeCatalog) {
    let names: Vec<&str> = catalog.primitives().iter().map(|p| p.name()).collect();
    let unique: HashSet<&str> = names.iter().copied().collect();
    assert!(
        names.len() == unique.len(),
        "a primitive is declared twice: {names:?}"
    );
    let mut reserved: Vec<&str> = RESERVED_NAMES
        .iter()
        .copied()
        .filter(|name| unique.contains(name))
        .collect();
    reserved.sort_unstable();
    assert!(
        reserved.is_empty(),
        "reserved names declared as primitives: {reserved:?}"
    );

    let declared = |p: &PrimitiveType| {
        if p.is_bool() {
            return true;
        }
        unique.contains(p.name())
    };
    let mut pairs = HashSet::new();
    for conversion in catalog.conversions() {
        for end in [&conversion.source, &conversion.target] {
            assert!(
                declared(end),
                "conversion end {} is not declared",
                end.name()
            );
        }
        assert!(
            pairs.insert((conversion.source.clone(), conversion.target.clone())),
            "a conversion is declared twice"
        );
    }
}

/// The names the query can read, in registration order: sources, each read
/// when a query needs it, and named queries, each built where it is named.
#[derive(Clone, Debug, Default)]
pub struct SchemaCatalog {
    order: Vec<String>,
    entries: HashMap<String, Source>,
    queries: HashMap<String, Arc<Expression>>,
    input: Option<String>,
}

impl SchemaCatalog {
    pub fn new() -> SchemaCatalog {
        SchemaCatalog::default()
    }

    /// Registers `name` with a value that is in memory.
    pub fn register(&mut self, name: &str, ty: NqlType, value: Value) {
        self.register_source(name, Source::value(ty, value));
    }

    /// Registers `name`; registering a name again replaces its entry and
    /// keeps its position.
    pub fn register_source(&mut self, name: &str, source: Source) {
        self.queries.remove(name);
        if self.entries.insert(name.to_string(), source).is_none() {
            self.order.push(name.to_string());
        }
    }

    /// Registers `name` as a named query, replacing a source of that name.
    pub fn register_query(&mut self, name: &str, query: Expression) {
        if self.entries.remove(name).is_some() {
            self.order.retain(|other| other != name);
        }
        self.queries.insert(name.to_string(), Arc::new(query));
    }

    /// Makes the source `name` the input: `it` at the root, and where it is
    /// one struct, its fields and links as names too.
    pub fn set_input(&mut self, name: &str) {
        assert!(self.entries.contains_key(name), "no source {name:?}");
        self.input = Some(name.to_string());
    }

    pub fn input(&self) -> Option<&str> {
        self.input.as_deref()
    }

    pub fn contains(&self, name: &str) -> bool {
        self.entries.contains_key(name) || self.queries.contains_key(name)
    }

    pub fn get_source(&self, name: &str) -> Option<&Source> {
        self.entries.get(name)
    }

    pub fn get_query(&self, name: &str) -> Option<&Arc<Expression>> {
        self.queries.get(name)
    }

    /// The names of the named queries, sorted.
    pub fn query_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.queries.keys().map(String::as_str).collect();
        names.sort_unstable();
        names
    }

    pub fn get_type(&self, name: &str) -> Option<&NqlType> {
        self.entries.get(name).map(|source| &source.ty)
    }

    /// The value of a source that is in memory.
    pub fn get_value(&self, name: &str) -> Option<&Value> {
        self.entries.get(name)?.reader.constant()
    }

    /// The registered sources' names, in registration order.
    pub fn names(&self) -> &[String] {
        &self.order
    }
}
