//! The scope of a point of the query: the frames in scope, each paired with
//! its context (docs/implementation/scope.md). Port of `planner/scope.py`.
//!
//! Python's scope is an immutable tuple passed down. Here it is a persistent
//! linked list of `Rc` links, so `enter` and `push` are cheap and give a new
//! scope while the old one stays valid. An output frame grows in place as its
//! struct's fields are built (`Rc<RefCell<..>>`), and every scope that holds
//! it sees the growth, as in Python.

use std::cell::RefCell;
use std::rc::Rc;

use crate::plan::catalog::{SchemaCatalog, TypeCatalog};
use crate::plan::node::{NodeId, Plan};
use crate::syntax::ast::{Binder, IT};
use crate::types::cardinality::Cardinality;
use crate::types::nql_type::{ElementKind, PrimitiveType};

/// The enclosing context `K` of an expression: it is built once per row of
/// `K` (docs/language/enclosing-context.md). Each frame of a scope is paired
/// with one: the context of what is built under the frame, which the frame's
/// names are paired with.
///
/// `input` is the node whose first `depth` axes are `K`: the input of the
/// nearest dot's body, projection step, filter or `group` argument that
/// encloses the expression in the query. It has more axes than `depth` when
/// that input's elements are themselves lists. It is None outside all of them,
/// where `K` is `()`. A name or literal lifted to the context is lifted to
/// `input`'s first `depth` axes, and a projection step takes it as its input.
#[derive(Clone, Copy, Debug)]
pub struct Context {
    pub input: Option<NodeId>,
    /// The number of axes of `K`: 0 without an input.
    pub depth: usize,
}

impl Context {
    /// `K`: the first `depth` axes of `input`, or `()` without one.
    pub fn cardinality(&self, plan: &Plan) -> Cardinality {
        match self.input {
            None => Vec::new(),
            Some(input) => {
                let mut cardinality = plan.output_type(input).cardinality();
                cardinality.truncate(self.depth);
                assert_eq!(cardinality.len(), self.depth, "an input has K's axes");
                cardinality
            }
        }
    }
}

/// The growing output frame of a struct: a struct literal's, a projection's
/// or a function argument's. Each entry maps a name to the node built for it.
#[derive(Clone, Debug, Default)]
pub struct OutputFrame {
    entries: Rc<RefCell<Vec<(String, NodeId)>>>,
}

impl OutputFrame {
    pub fn push(&self, name: &str, node: NodeId) {
        self.entries.borrow_mut().push((name.to_string(), node));
    }

    pub fn lookup(&self, name: &str) -> Option<NodeId> {
        let entries = self.entries.borrow();
        let mut matching = entries.iter().filter(|(entry_name, _)| entry_name == name);
        matching.next().map(|(_, node)| *node)
    }

    /// The entries so far, in order.
    pub fn entries(&self) -> Vec<(String, NodeId)> {
        self.entries.borrow().clone()
    }
}

/// The fields of the element that a projection, a value projection, a filter
/// or a function argument such as `group`'s `by:` or `into:` is applied to, as
/// names. It binds no name; a `BoundNameFrame` above it binds the element. A
/// field resolves to an input field of `input`.
///
/// Its context is the input's rows, or fewer of them, and then each field is a
/// list of the input's elements in that row (`group`'s `into:`).
#[derive(Clone, Debug)]
pub struct InputFrame {
    pub input: NodeId,
}

impl InputFrame {
    pub fn lookup(&self, plan: &Plan, name: &str) -> Option<Resolution> {
        match plan.output_type(self.input).element_kind() {
            ElementKind::Struct(input_struct) if input_struct.field(name).is_some() => {
                Some(Resolution::InputField {
                    producer: self.input,
                    field_name: name.to_string(),
                })
            }
            _ => None,
        }
    }
}

/// The frame that binds a bound name, `it` or a binder's name, to a bound
/// value, `input`, and contributes no other names
/// (docs/implementation/scope.md). A projection, a value projection, a filter
/// and a function argument push one over their element, above its input
/// frame; a dot `x.body` pushes one over `x` alone, for `body`, whose first
/// step resolves it; a pipe `x | e` pushes one over `x` as a whole for `e`.
#[derive(Clone, Debug)]
pub struct BoundNameFrame {
    pub input: NodeId,
    pub bound_name: String,
}

impl BoundNameFrame {
    pub fn lookup(&self, name: &str) -> Option<Resolution> {
        (name == self.bound_name).then_some(Resolution::Node(self.input))
    }
}

/// The root frame at the bottom of the initial scope, so local bindings shadow
/// its names: the schema catalog's tables, then the names of the primitive
/// types, `bool` and the type catalog's, so a table hides a type of its name.
#[derive(Clone, Copy)]
pub struct CatalogFrame<'a> {
    pub catalog: &'a SchemaCatalog,
    pub type_catalog: &'a dyn TypeCatalog,
}

impl CatalogFrame<'_> {
    pub fn lookup(&self, name: &str) -> Option<Resolution> {
        if self.catalog.contains(name) {
            return Some(Resolution::Table(name.to_string()));
        }
        let declared = self.type_catalog.primitives().iter();
        let declared = declared.map(|primitive| PrimitiveType::Catalog(primitive.clone()));
        let mut primitives = std::iter::once(PrimitiveType::Bool).chain(declared);
        primitives
            .find(|primitive| primitive.name() == name)
            .map(Resolution::TypeName)
    }
}

#[derive(Clone)]
pub enum Frame<'a> {
    Output(OutputFrame),
    Input(InputFrame),
    BoundName(BoundNameFrame),
    Catalog(CatalogFrame<'a>),
}

/// What a name resolves to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolution {
    /// A node: a bound value, or a sibling in an output frame.
    Node(NodeId),
    /// Field `field_name` of an input frame's element: the builder reads it
    /// from `producer`, the frame's input.
    InputField {
        producer: NodeId,
        field_name: String,
    },
    /// A table of the schema catalog, for which the builder adds a fresh scan.
    Table(String),
    /// A primitive type's name, for which the builder adds a fresh literal
    /// whose value is the type.
    TypeName(PrimitiveType),
}

struct Link<'a> {
    context: Context,
    frame: Frame<'a>,
    parent: Option<Rc<Link<'a>>>,
}

/// The frames in scope at a point of the query, in the order they were
/// pushed, each paired with its context (docs/implementation/scope.md). The
/// context of the last frame pushed is the context `K` of what is built
/// there. A scope is not changed: pushing frames gives a new one, though an
/// output frame grows in place as its struct's fields are built.
#[derive(Clone)]
pub struct Scope<'a> {
    head: Rc<Link<'a>>,
}

impl<'a> Scope<'a> {
    /// The scope a query starts in: the catalog's tables and the type names,
    /// in the context `()`.
    pub fn root(catalog: &'a SchemaCatalog, type_catalog: &'a dyn TypeCatalog) -> Scope<'a> {
        let context = Context {
            input: None,
            depth: 0,
        };
        let frame = Frame::Catalog(CatalogFrame {
            catalog,
            type_catalog,
        });
        Scope {
            head: Rc::new(Link {
                context,
                frame,
                parent: None,
            }),
        }
    }

    /// The context `K` of what is built in this scope.
    pub fn context(&self) -> Context {
        self.head.context
    }

    /// The frame pushed last.
    pub fn last_frame(&self) -> &Frame<'a> {
        &self.head.frame
    }

    /// This scope with `frames` pushed in a new context: what is built under
    /// them is built once per row of `context`. A projection, a value
    /// projection, a filter and a function argument enter their element's
    /// frames.
    pub fn enter(&self, plan: &Plan, context: Context, frames: Vec<Frame<'a>>) -> Scope<'a> {
        let cardinality = context.cardinality(plan);
        let mut head = self.head.clone();
        for frame in frames {
            if let Frame::Input(input_frame) = &frame {
                let input = plan.output_type(input_frame.input).cardinality();
                assert!(
                    input.starts_with(&cardinality),
                    "an input frame's input must start with its context"
                );
            }
            head = Rc::new(Link {
                context,
                frame,
                parent: Some(head),
            });
        }
        Scope { head }
    }

    /// This scope with `frames` pushed in the same context.
    pub fn push(&self, plan: &Plan, frames: Vec<Frame<'a>>) -> Scope<'a> {
        self.enter(plan, self.context(), frames)
    }

    /// The (context, frame) records, innermost first.
    fn records(&self) -> impl Iterator<Item = (Context, &Frame<'a>)> {
        let mut next = Some(&self.head);
        std::iter::from_fn(move || {
            let link = next?;
            next = link.parent.as_ref();
            Some((link.context, &link.frame))
        })
    }
}

/// Resolve `name` in `scope` (docs/language/names.md).
///
/// Walks the frames innermost to outermost and takes the first frame whose
/// lookup finds the name. A `BoundNameFrame` sits above the input frame of its
/// element, so a bound name is found before the element's fields, a nested
/// step reaches an enclosing element by its binder's name, and a name of an
/// inner frame hides it.
///
/// `it` is the exception: it names the bound value of the innermost
/// `BoundNameFrame` only, and nothing when that frame's bound name is written
/// (`innermost_bound_name` tells which).
///
/// Returns what the name resolves to, and the context of the frame it resolved
/// in: the rows the name is paired with.
pub fn resolve(plan: &Plan, scope: &Scope<'_>, name: &str) -> Option<(Resolution, Context)> {
    for (context, frame) in scope.records() {
        if name == IT {
            // `it` names the bound value of the innermost `BoundNameFrame` only.
            match frame {
                Frame::BoundName(bound) if bound.bound_name == IT => {
                    return Some((Resolution::Node(bound.input), context));
                }
                Frame::BoundName(_) => return None,
                _ => continue,
            }
        }
        let found = match frame {
            Frame::Output(output) => output.lookup(name).map(Resolution::Node),
            Frame::Input(input) => input.lookup(plan, name),
            Frame::BoundName(bound) => bound.lookup(name),
            Frame::Catalog(catalog) => catalog.lookup(name),
        };
        if let Some(found) = found {
            return Some((found, context));
        }
    }
    None
}

/// The name a `BoundNameFrame` binds: the binder's, or `it` without one.
pub fn bound_name(binder: Option<&Binder>) -> String {
    match binder {
        None => IT.to_string(),
        Some(binder) => binder.name.clone(),
    }
}

/// The innermost `BoundNameFrame`, or None outside any.
pub fn innermost_bound_frame<'s>(scope: &'s Scope<'_>) -> Option<&'s BoundNameFrame> {
    scope.records().find_map(|(_, frame)| match frame {
        Frame::BoundName(bound) => Some(bound),
        _ => None,
    })
}

/// The bound name of the innermost `BoundNameFrame`: what `it` would have to
/// be to resolve there. None outside any such frame.
pub fn innermost_bound_name<'s>(scope: &'s Scope<'_>) -> Option<&'s str> {
    innermost_bound_frame(scope).map(|frame| frame.bound_name.as_str())
}
