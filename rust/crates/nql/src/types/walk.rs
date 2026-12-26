//! One walk over a type's parts, for every traversal of a type.

use super::element::{FieldDef, Kind, StructType};
use super::ty::{cardinality_of, element_kind, element_of, wrap, NqlType};

/// A traversal of a type: at each type, `ty` or a struct field's, seen with
/// its outer list levels, `enter` is called, then the type of each field of
/// the struct under those levels is walked in order, then `leave` is called
/// with the fields' results in field order (empty where a primitive is under
/// them).
pub trait Walker<R> {
    fn enter(&mut self, _ty: &NqlType) {}
    fn leave(&mut self, ty: &NqlType, fields: Vec<R>) -> R;
}

/// Walks `ty` depth first and gives `leave`'s result for it (Python's
/// `walk.type`).
pub fn walk_type<R>(ty: &NqlType, walker: &mut dyn Walker<R>) -> R {
    walker.enter(ty);
    match element_kind(ty) {
        Kind::Struct(StructType { fields, .. }) => {
            let results = fields
                .iter()
                .map(|f| walk_type(&f.ty, walker))
                .collect::<Vec<R>>();
            walker.leave(ty, results)
        }
        _ => walker.leave(ty, Vec::new()),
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

/// `ty` rewritten top down: at each type, `ty` or a struct field's, seen with
/// its outer list levels, `replace` gives its replacement, which the walk does
/// not enter, or None, and the walk rebuilds the type from its fields'
/// rewrites, keeping its list levels and whether the struct under them is
/// optional.
pub fn rewrite(ty: &NqlType, replace: &mut dyn FnMut(&NqlType) -> Option<NqlType>) -> NqlType {
    if let Some(replacement) = replace(ty) {
        return replacement;
    }
    match element_kind(ty) {
        Kind::Struct(StructType {
            fields,
            name,
            links,
        }) => {
            let rewritten = fields
                .iter()
                .map(|f| FieldDef {
                    name: f.name.clone(),
                    ty: rewrite(&f.ty, replace),
                })
                .collect();
            let rewritten = StructType {
                fields: rewritten,
                name: name.clone(),
                links: links.clone(),
            };
            let element = NqlType::new(rewritten, element_of(ty).optional);
            wrap(element, &cardinality_of(ty))
        }
        _ => ty.clone(),
    }
}
