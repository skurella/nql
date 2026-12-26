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
use crate::plan::dynamic::is_dynamic;
use crate::plan::node::{NodeId, Plan};
use crate::syntax::ast::{Binder, IT};
use crate::types::cardinality::{prefix, same_cardinality, Axis, Cardinality};
use crate::types::element::{Kind, PrimitiveType};
use crate::types::ty::{cardinality_of, element_kind};

/// The enclosing context `K` of an expression: it is built once per row of
/// `K` (docs/language/enclosing-context.md). Each frame of a scope is paired
/// with one: the context of what is built under the frame, which the frame's
/// names are paired with.
///
/// `input` is the node whose first `depth` axes are `K`: the input of the
/// nearest dot's body, projection step, filter or `group` argument that
/// encloses the expression in the query. It has more axes than `depth` when
/// that input's elements are themselves lists. It is None outside all of
/// them, where `K` is `()`.
#[derive(Clone, Debug)]
pub struct Context {
    pub input: Option<NodeId>,
    pub depth: usize,
    cardinality: Cardinality,
}

impl Context {
    /// The context outside every dot, projection and filter: `K` is `()`.
    pub fn root() -> Context {
        Context {
            input: None,
            depth: 0,
            cardinality: Vec::new(),
        }
    }

    /// The context of the first `depth` axes of `input`.
    pub fn new(plan: &Plan, input: NodeId, depth: usize) -> Context {
        let mut cardinality = cardinality_of(plan.ty(input));
        assert!(depth <= cardinality.len());
        cardinality.truncate(depth);
        Context {
            input: Some(input),
            depth,
            cardinality,
        }
    }

    /// `K`: the first `depth` axes of `input`, or `()` without one.
    pub fn cardinality(&self) -> &[Axis] {
        &self.cardinality
    }

    /// Whether `other` is the same context: the same input and depth.
    pub fn same(&self, other: &Context) -> bool {
        if self.input != other.input {
            return false;
        }
        self.depth == other.depth
    }
}

/// The growing output frame of a struct: a struct literal's, a projection's
/// or a function argument's. Each entry maps a name to the node built for it.
#[derive(Clone, Debug, Default)]
pub struct OutputFrame {
    entries: Rc<RefCell<Vec<(String, NodeId)>>>,
}

impl OutputFrame {
    pub fn new() -> OutputFrame {
        OutputFrame::default()
    }

    pub fn push(&self, name: &str, node: NodeId) {
        self.entries.borrow_mut().push((name.to_string(), node));
    }

    pub fn lookup(&self, name: &str) -> Option<NodeId> {
        self.entries
            .borrow()
            .iter()
            .find(|(entry_name, _)| entry_name == name)
            .map(|(_, node)| *node)
    }

    /// The entries so far, in order.
    pub fn entries(&self) -> Vec<(String, NodeId)> {
        self.entries.borrow().clone()
    }
}

/// The fields of the element that a projection, a value projection, a filter
/// or a function argument such as `group`'s `by:` or `into:` is applied to,
/// as names. It binds no name; a `BoundNameFrame` above it binds the element.
/// A field resolves to an `InputField` of `input`.
///
/// Its context is the input's rows, or fewer of them, and then each field is a
/// list of the input's elements in that row (`group`'s `into:`).
#[derive(Clone, Debug)]
pub struct InputFrame {
    pub input: NodeId,
}

impl InputFrame {
    pub fn lookup(&self, plan: &Plan, name: &str) -> Option<Resolution> {
        match element_kind(plan.ty(self.input)) {
            // A stored field, or a link.
            Kind::Struct(input_struct)
                if input_struct.has_field(name) || input_struct.link(name).is_some() =>
            {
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
    /// A frame binding `it`.
    pub fn it(input: NodeId) -> BoundNameFrame {
        BoundNameFrame {
            input,
            bound_name: IT.to_string(),
        }
    }

    /// A frame binding the name `binder` gives, or `it` without one.
    pub fn bound(input: NodeId, binder: Option<&Binder>) -> BoundNameFrame {
        BoundNameFrame {
            input,
            bound_name: bound_name(binder),
        }
    }

    pub fn lookup(&self, name: &str) -> Option<Resolution> {
        (name == self.bound_name).then_some(Resolution::Node(self.input))
    }
}

#[derive(Clone, Debug)]
pub enum Frame {
    Output(OutputFrame),
    Input(InputFrame),
    BoundName(BoundNameFrame),
    /// The root frame, at the bottom of the initial scope, so local bindings
    /// shadow its names: the schema catalog's tables, then the names of the
    /// primitive types, `bool` and the type catalog's, so a table hides a type
    /// of its name. The builder adds a fresh node per lookup.
    Catalog,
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
    /// An entry of the schema catalog.
    Table(String),
    /// The name of a primitive type.
    Type(PrimitiveType),
}

struct Link {
    context: Rc<Context>,
    frame: Frame,
    parent: Option<Rc<Link>>,
}

/// The frames in scope at a point of the query, in the order they were
/// pushed, each paired with its context (docs/implementation/scope.md). The
/// context of the last frame pushed is the context `K` of what is built
/// there. A scope is not changed: pushing frames gives a new one, though an
/// output frame grows in place as its struct's fields are built.
#[derive(Clone)]
pub struct Scope {
    head: Rc<Link>,
}

impl Scope {
    /// The scope a query starts in: the catalog's tables and the type names, in
    /// the context `()`.
    pub fn root() -> Scope {
        Scope {
            head: Rc::new(Link {
                context: Rc::new(Context::root()),
                frame: Frame::Catalog,
                parent: None,
            }),
        }
    }

    /// The context `K` of what is built in this scope.
    pub fn context(&self) -> &Context {
        &self.head.context
    }

    /// The frame pushed last.
    pub fn last_frame(&self) -> &Frame {
        &self.head.frame
    }

    /// This scope with `frames` pushed in a new context: what is built under
    /// them is built once per row of `context`. A projection, a value
    /// projection, a filter and a function argument enter their element's
    /// frames.
    pub fn enter(&self, plan: &Plan, context: Context, frames: Vec<Frame>) -> Scope {
        let context = Rc::new(context);
        let mut head = self.head.clone();
        for frame in frames {
            if let Frame::Input(input_frame) = &frame {
                assert!(
                    same_cardinality(
                        prefix(
                            &cardinality_of(plan.ty(input_frame.input)),
                            context.cardinality().len()
                        ),
                        context.cardinality()
                    ),
                    "an input frame's input must start with its context"
                );
            }
            head = Rc::new(Link {
                context: context.clone(),
                frame,
                parent: Some(head),
            });
        }
        Scope { head }
    }

    /// This scope with `frames` pushed in the same context.
    pub fn push(&self, plan: &Plan, frames: Vec<Frame>) -> Scope {
        self.enter(plan, self.context().clone(), frames)
    }

    /// The (context, frame) records, innermost first.
    pub fn records(&self) -> impl Iterator<Item = (&Context, &Frame)> {
        let mut next = Some(&self.head);
        std::iter::from_fn(move || {
            let link = next?;
            next = link.parent.as_ref();
            Some((&*link.context, &link.frame))
        })
    }
}

/// Resolve `name` in `scope` (docs/language/names.md).
///
/// Walks the frames innermost to outermost and takes the first frame whose
/// lookup finds the name. A `BoundNameFrame` sits above the input frame of
/// its element, so a bound name is found before the element's fields, a
/// nested step reaches an enclosing element by its binder's name, and a name
/// of an inner frame hides it.
///
/// `it` is the exception: it names the bound value of the innermost
/// `BoundNameFrame` only, and nothing when that frame's bound name is written
/// (`innermost_bound_name` tells which).
///
/// Returns what the name resolves to, and the length of the context of the
/// frame it resolved in: the rows the name is paired with.
pub fn resolve(
    plan: &Plan,
    catalog: &SchemaCatalog,
    types: &dyn TypeCatalog,
    scope: &Scope,
    name: &str,
) -> Option<(Resolution, usize)> {
    for (context, frame) in scope.records() {
        if name == IT {
            // `it` names the bound value of the innermost `BoundNameFrame` only.
            match frame {
                Frame::BoundName(bound) if bound.bound_name == IT => {
                    return Some((Resolution::Node(bound.input), context.cardinality().len()));
                }
                Frame::BoundName(_) => return None,
                _ => continue,
            }
        }
        let found = match frame {
            Frame::Output(output) => output.lookup(name).map(Resolution::Node),
            Frame::Input(input) => input.lookup(plan, name),
            Frame::BoundName(bound) => bound.lookup(name),
            Frame::Catalog => {
                if catalog.contains(name) {
                    Some(Resolution::Table(name.to_string()))
                } else {
                    types.named(name).map(Resolution::Type)
                }
            }
        };
        if let Some(found) = found {
            return Some((found, context.cardinality().len()));
        }
    }
    dynamic_field(plan, scope, name)
}

/// The names that resolve in `scope`, those of the query first, then the
/// catalog's: what an error about a missing name lists. Type names are left out.
pub fn visible_names(plan: &Plan, catalog: &SchemaCatalog, scope: &Scope) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut add = |name: &str| {
        if !names.iter().any(|other| other == name) {
            names.push(name.to_string());
        }
    };
    for (_, frame) in scope.records() {
        match frame {
            Frame::Output(output) => output.entries().iter().for_each(|(name, _)| add(name)),
            Frame::Input(input) => {
                if let Kind::Struct(record) = element_kind(plan.ty(input.input)) {
                    record.fields.iter().for_each(|field| add(&field.name));
                    for link in record.links.iter().flat_map(|links| links.all()) {
                        add(&link.name);
                    }
                }
            }
            Frame::BoundName(bound) => add(&bound.bound_name),
            Frame::Catalog => {
                catalog.names().iter().for_each(|name| add(name));
                catalog.query_names().iter().for_each(|name| add(name));
            }
        }
    }
    names
}

/// A name nothing else has is a field of the innermost dynamic element: the
/// element of an input frame that is `dynamic`.
fn dynamic_field(plan: &Plan, scope: &Scope, name: &str) -> Option<(Resolution, usize)> {
    if name == IT {
        return None;
    }
    scope.records().find_map(|(context, frame)| match frame {
        Frame::Input(input) if is_dynamic(plan.ty(input.input)) => Some((
            Resolution::InputField {
                producer: input.input,
                field_name: name.to_string(),
            },
            context.cardinality().len(),
        )),
        _ => None,
    })
}

/// The name a `BoundNameFrame` binds: the binder's, or `it` without one.
pub fn bound_name(binder: Option<&Binder>) -> String {
    match binder {
        None => IT.to_string(),
        Some(binder) => binder.name.clone(),
    }
}

/// The innermost `BoundNameFrame`, or None outside any.
pub fn innermost_bound_frame(scope: &Scope) -> Option<&BoundNameFrame> {
    scope.records().find_map(|(_, frame)| match frame {
        Frame::BoundName(bound) => Some(bound),
        _ => None,
    })
}

/// The bound name of the innermost `BoundNameFrame`: what `it` would have to
/// be to resolve there. None outside any such frame.
pub fn innermost_bound_name(scope: &Scope) -> Option<String> {
    innermost_bound_frame(scope).map(|frame| frame.bound_name.clone())
}
