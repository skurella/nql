//! `recurse(start, step, distinct: {…}, max_depth: n)`: the elements reached
//! from `start` by applying `step` again and again, breadth first, each once.

use std::sync::Arc;

use crate::error::{ErrorKind, NqlError};
use crate::plan::derive::unified;
use crate::plan::functions::{Call, Doc, Function, Parameter, PassedBy};
use crate::plan::node::{NodeId, NodeKind};
use crate::stdlib::text::is_int;
use crate::syntax::span::Span;
use crate::types::cardinality::{Alignment, Axis, Cardinality, Minted};
use crate::types::element::Kind;
use crate::types::syntax::type_syntax;
use crate::types::ty::{
    cardinality_of, element_kind, element_of, is_optional_at, list_depth, same_type_with, strip,
    wrap, NqlType,
};

fn annotation_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Annotation, message, span)
}

pub struct RecurseFunction {
    parameters: Vec<Parameter>,
}

impl RecurseFunction {
    #[allow(clippy::new_without_default)]
    pub fn new() -> RecurseFunction {
        let named = |name, example| Parameter {
            name,
            ty: None,
            passed_by: PassedBy::Name,
            default: None,
            example: Some(example),
        };
        RecurseFunction {
            parameters: vec![
                Parameter::positional("start", None),
                Parameter::positional("step", None),
                named("distinct", "{name}"),
                named("max_depth", "3"),
            ],
        }
    }
}

/// A list per row of `context`, on a fresh axis, of `element`.
fn level(context: &[Axis], element: &NqlType, optional: bool) -> NqlType {
    let mut cardinality: Cardinality = context.to_vec();
    cardinality.push(Axis::new(Alignment::minted(Minted::Rows), optional));
    wrap(element.clone(), &cardinality)
}

fn present(ty: &NqlType) -> NqlType {
    NqlType::new(ty.kind.clone(), false)
}

impl Function for RecurseFunction {
    fn name(&self) -> &str {
        "recurse"
    }

    fn signatures_parameters(&self) -> Vec<&[Parameter]> {
        vec![&self.parameters]
    }

    fn doc(&self) -> Option<Doc> {
        Some(Doc {
            summary: "The elements reached from `start` by applying `step` over and over, \
                      breadth first, each once.",
            example: "recurse(1, n => [n * 2, n * 3], max_depth: 2)",
        })
    }

    fn build(self: Arc<Self>, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        // The elements: what `start` is, or what it holds.
        let start = call.argument("start")?.node;
        let start_type = call.plan().ty(start).clone();
        let context = call.context();
        let depth = context.len();
        if list_depth(&start_type) > depth + 1 {
            return Err(annotation_error(
                "recurse starts from a value or a list, not a list of lists",
                call.span(),
            ));
        }
        let is_list = list_depth(&start_type) > depth;
        // The lists inside an element are gathered level by level, so their
        // alignments are the result's own.
        let own = |ty: &NqlType| unified(std::slice::from_ref(ty), Minted::Rows).expect("one type");
        let mut element = own(&present(strip(&start_type, list_depth(&start_type))));
        let mut start = start;

        // The step, built once per element of a level. Where it gives a type
        // the start's elements widen to, both take that type and the step is
        // built again.
        let mut widened = false;
        let (frontier, step, step_type) = loop {
            call.trial();
            let frontier_type = level(&context, &element, false);
            let frontier = call.add(NodeKind::Placeholder, frontier_type);
            call.set_span(frontier, call.span());
            let step = call.apply_expression("step", frontier)?;
            let step_type = call.plan().ty(step).clone();
            let given = present(strip(&step_type, list_depth(&step_type)));
            let common = unified(&[element.clone(), given], Minted::Rows);
            let wider = common.filter(|c| !same_type_with(c, &element, false, false));
            let Some(wider) = wider.filter(|_| !widened) else {
                break (frontier, step, step_type);
            };
            widened = true;
            call.undo();
            element = own(&present(&wider));
        };
        if widened {
            start = call.coerce(start, &element, call.span());
        }
        let given = present(strip(&step_type, list_depth(&step_type)));
        if list_depth(&step_type) > depth + 2 {
            return Err(annotation_error(
                "recurse's step gives an element or a list of them, not a list of lists",
                call.span(),
            ));
        }
        // What the step gives must do as an element.
        let fits = unified(&[element.clone(), given.clone()], Minted::Rows)
            .is_some_and(|common| same_type_with(&common, &element, false, false));
        if !fits {
            return Err(annotation_error(
                format!(
                    "recurse's step gives {}, but the elements are {}",
                    type_syntax(&given),
                    type_syntax(&element)
                ),
                call.span(),
            ));
        }
        let step = match same_type_with(&given, &element, false, false) {
            true => step,
            false => call.coerce(step, &element, call.span()),
        };

        // The key, built once per candidate element.
        let candidate_type = level(&context, &element, false);
        let candidates = call.add(NodeKind::Placeholder, candidate_type);
        call.set_span(candidates, call.span());
        let key = if call.uses_default_argument("distinct") {
            None
        } else {
            Some(call.apply_argument("distinct", candidates, None)?)
        };

        let max_depth = if call.uses_default_argument("max_depth") {
            None
        } else {
            let argument = call.argument("max_depth")?;
            let ty = call.plan().ty(argument.node);
            let is_int = matches!(element_kind(ty), Kind::Primitive(p) if is_int(p));
            if list_depth(ty) != depth || element_of(ty).optional || !is_int {
                return Err(annotation_error(
                    "'max_depth:' must be an int",
                    argument.span,
                ));
            }
            Some(argument.node)
        };

        let optional = is_list && is_optional_at(&start_type, depth);
        let cardinality: Cardinality = cardinality_of(&start_type)[..depth].to_vec();
        let output_type = level(&cardinality, &element, optional);
        Ok(call.add(
            NodeKind::Recurse {
                start,
                frontier,
                step,
                candidates,
                key,
                max_depth,
                depth,
            },
            output_type,
        ))
    }
}
