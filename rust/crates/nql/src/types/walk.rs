//! One walk over a type's parts, for every traversal of a type.

use super::element::{Element, FieldDef, StructType};
use super::ty::NqlType;

/// A traversal of a type: `enter` is called at each type, then each
/// field's type is walked in order, then `leave` is called with the fields'
/// results in field order (empty where the element is a primitive).
pub trait Walker<R> {
    fn enter(&mut self, _ty: &NqlType) {}
    fn leave(&mut self, ty: &NqlType, fields: Vec<R>) -> R;
}

/// Walks `ty` depth first and gives `leave`'s result for it (Python's
/// `walk.type`).
pub fn walk_type<R>(ty: &NqlType, walker: &mut dyn Walker<R>) -> R {
    walker.enter(ty);
    match &ty.element {
        Element::Primitive(_) => walker.leave(ty, Vec::new()),
        Element::Struct(StructType { fields }) => {
            let results = fields
                .iter()
                .map(|f| walk_type(&f.ty, walker))
                .collect::<Vec<R>>();
            walker.leave(ty, results)
        }
    }
}

struct LeaveOnly<F>(F);

impl<R, F: FnMut(&NqlType, Vec<R>) -> R> Walker<R> for LeaveOnly<F> {
    fn leave(&mut self, ty: &NqlType, fields: Vec<R>) -> R {
        (self.0)(ty, fields)
    }
}

/// `walk_type` with only a `leave` closure.
pub fn walk_leave<R>(ty: &NqlType, leave: impl FnMut(&NqlType, Vec<R>) -> R) -> R {
    walk_type(ty, &mut LeaveOnly(leave))
}

/// `ty` rewritten top down: at each type, `replace` gives its replacement,
/// which the walk does not enter, or None, and the walk rebuilds the type
/// from its fields' rewrites, keeping its own cardinality and whether it is
/// optional.
pub fn rewrite(ty: &NqlType, replace: &mut dyn FnMut(&NqlType) -> Option<NqlType>) -> NqlType {
    if let Some(replacement) = replace(ty) {
        return replacement;
    }
    match &ty.element {
        Element::Primitive(_) => ty.clone(),
        Element::Struct(StructType { fields }) => {
            let rewritten = fields
                .iter()
                .map(|f| FieldDef {
                    name: f.name.clone(),
                    ty: rewrite(&f.ty, replace),
                })
                .collect();
            NqlType {
                element: Element::Struct(StructType { fields: rewritten }),
                cardinality: ty.cardinality.clone(),
                optional: ty.optional,
            }
        }
    }
}
