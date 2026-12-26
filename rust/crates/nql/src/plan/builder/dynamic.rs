//! The builder's handling of `dynamic` values: steps, filters and casts on
//! them, `struct(…)` types, and the messages that say which cast to write.

use super::*;
use crate::plan::dynamic::{dynamic_type, is_dynamic, DynamicNode};
use crate::syntax::names::quoted;
use crate::types::ty::strip;

/// Whether the innermost level of the type `target` names is `dynamic`, or a
/// struct.
fn innermost(target: &TypeValue) -> &TypeKind {
    match &target.kind {
        TypeKind::List(item) => innermost(item),
        kind => kind,
    }
}

fn is_dynamic_primitive(kind: &TypeKind) -> bool {
    matches!(kind, TypeKind::Primitive(p) if p.qualified_name() == "dynamic")
}

fn list_levels(target: &TypeValue) -> usize {
    match &target.kind {
        TypeKind::List(item) => 1 + list_levels(item),
        _ => 0,
    }
}

/// The fields a `group`'s `by: {a, b}` names, as a struct type's, each
/// `text`, as keys often are.
fn grouped_by(named: &[ast::NamedArgument]) -> Option<String> {
    let by = named.iter().find(|argument| argument.name == "by")?;
    let Expression::Struct(struct_) = &*by.expr else {
        return None;
    };
    let fields = struct_.fields.iter().map(|field| match field {
        Field::Named(field) => match &*field.expr {
            Expression::NameRef(name) if name.name == field.name => {
                Some(format!("{}: text", quoted(&field.name)))
            }
            _ => None,
        },
        Field::Star(_) => None,
    });
    Some(fields.collect::<Option<Vec<_>>>()?.join(", "))
}

/// The expression as the query writes it, for a name or a path of fields.
fn written(expr: &Expression) -> Option<String> {
    match expr {
        Expression::NameRef(n) => Some(quoted(&n.name).into_owned()),
        Expression::FieldAccess(f) => Some(format!(".{}", quoted(&f.name))),
        Expression::Dot(d) => Some(written(&d.source)? + &written(&d.body)?),
        Expression::AssertPresent(a) => Some(written(&a.operand)? + "!"),
        _ => None,
    }
}

impl<'a> Builder<'a> {
    /// The read of a field of a `dynamic` element.
    pub(super) fn dynamic_field(&mut self, producer: NodeId, field_name: &str) -> NodeId {
        let output_type = wrap(dynamic_type(true), &cardinality_of(self.ty(producer)));
        self.add_node(
            NodeKind::Dynamic(DynamicNode::Field {
                producer,
                field_name: field_name.to_string(),
            }),
            output_type,
        )
    }

    /// Whether `node` is one dynamic value per row of `K`, which a step looks
    /// inside.
    pub(super) fn is_one_dynamic(&self, node: NodeId, scope: &Scope) -> bool {
        list_depth(self.ty(node)) == scope.context().cardinality().len()
            && is_dynamic(self.ty(node))
    }

    /// The elements of the one dynamic value `source`.
    pub(super) fn dynamic_elements(&mut self, source: NodeId, span: Span) -> NodeId {
        let mut cardinality = cardinality_of(self.ty(source));
        cardinality.push(Axis::new(Alignment::minted(Minted::Dynamic), false));
        let elements = self.add_node(
            NodeKind::Dynamic(DynamicNode::Elements { input: source }),
            wrap(dynamic_type(true), &cardinality),
        );
        self.set_span(elements, span);
        elements
    }

    /// `value`, one per element of `source`'s elements, as one dynamic value.
    pub(super) fn dynamic_collect(&mut self, source: NodeId, value: NodeId, span: Span) -> NodeId {
        let cardinality = cardinality_of(self.ty(source));
        let collect = self.add_node(
            NodeKind::Dynamic(DynamicNode::Collect {
                input: source,
                value,
            }),
            wrap(dynamic_type(true), &cardinality),
        );
        self.set_span(collect, span);
        collect
    }

    /// A cast from or to `dynamic` of the value `depth` levels in of
    /// `operand`, giving `output` there.
    pub(super) fn dynamic_cast(
        &mut self,
        operand: NodeId,
        output: NqlType,
        cast_if: bool,
        depth: usize,
        span: Span,
    ) -> NodeId {
        let axes = cardinality_of(self.ty(operand));
        let cast = self.add_node(
            NodeKind::Dynamic(DynamicNode::Cast {
                operand,
                cast_if,
                depth,
            }),
            wrap(output, &axes[..depth]),
        );
        self.set_span(cast, span);
        cast
    }

    /// The casts `visit_cast` does not do: those from or to `dynamic`, and
    /// those whose target holds a struct. None for the others.
    pub(super) fn cast_dynamic_or_struct(
        &mut self,
        node: &ast::Cast,
        operand: NodeId,
        target: &TypeValue,
        scope: &Scope,
    ) -> Result<Option<NodeId>, NqlError> {
        let element = innermost(target);
        let from_dynamic = is_dynamic(self.ty(operand));
        if !from_dynamic && !is_dynamic_primitive(element) {
            if let TypeKind::Struct(_) = element {
                if element_kind(self.ty(operand)).as_struct().is_some() {
                    return Err(unsupported_error(
                        "casts between struct types are not supported yet",
                        node.span,
                    ));
                }
                let source = element_kind(self.ty(operand)).as_primitive();
                let source = source.expect("not a struct").name();
                return Err(annotation_error(
                    format!("cannot cast {source} to a struct"),
                    node.span,
                ));
            }
            return Ok(None);
        }

        let depth = scope.context().cardinality().len();
        let value_type = strip(self.ty(operand), depth).clone();
        let mut output = cast_type(Some(&value_type), target).map_err(|problem| {
            let message = match problem {
                Mismatch::Levels => {
                    let levels = list_levels(target);
                    let plural = if levels == 1 { "" } else { "s" };
                    format!(
                        "the cast's target has {levels} list level{plural}, \
                         but the value has {}",
                        list_depth(&value_type)
                    )
                }
                Mismatch::Other(message) => message,
            };
            annotation_error(message, node.span)
        })?;
        if node.cast_if {
            output.optional = true;
        }
        Ok(Some(self.dynamic_cast(
            operand,
            output,
            node.cast_if,
            depth,
            node.span,
        )))
    }

    /// `struct(name: T, …)`: the struct type of the named types, one per row
    /// of the context, or one per element of the one list argument.
    pub(super) fn visit_struct_type(
        &mut self,
        node: &ast::Call,
        scope: &Scope,
    ) -> Result<NodeId, NqlError> {
        if !node.args.is_empty() {
            return Err(annotation_error(
                "struct() takes named arguments, e.g. struct(id: int)",
                node.span,
            ));
        }
        let context = scope.context().cardinality().to_vec();
        let mut names: Vec<String> = Vec::new();
        let mut arguments = Vec::new();
        for argument in &node.named_args {
            if names.contains(&argument.name) {
                return Err(annotation_error(
                    format!("duplicate argument {}", py_repr_str(&argument.name)),
                    argument.span,
                ));
            }
            if argument.name == IT {
                return Err(annotation_error(
                    "an argument cannot be named 'it'",
                    argument.span,
                ));
            }
            let value = self.visit(&argument.expr, scope)?;
            let ty = self.ty(value);
            let is_type = element_kind(ty).as_primitive().is_some_and(|p| p.is_type());
            if !is_type || element_of(ty).optional {
                return Err(annotation_error(
                    format!("struct() takes types, but {} is not one", argument.name),
                    argument.expr.span(),
                ));
            }
            names.push(argument.name.clone());
            arguments.push(value);
        }

        // As a scalar function: the arguments at `K` are lifted to the list.
        let lists: Vec<NodeId> = arguments
            .iter()
            .copied()
            .filter(|a| list_depth(self.ty(*a)) > context.len())
            .collect();
        let cardinality = match lists.as_slice() {
            [] => context,
            [donor] => {
                let donor = *donor;
                for argument in &mut arguments {
                    *argument = self.lift_operand(*argument, donor, node.span);
                }
                cardinality_of(self.ty(donor))
            }
            _ => {
                return Err(annotation_error(
                    "struct() cannot be applied between two lists",
                    node.span,
                ))
            }
        };
        let output_type = wrap(NqlType::new(PrimitiveType::type_(), false), &cardinality);
        Ok(self.add_node(
            NodeKind::StructType {
                names,
                arguments,
                depth: cardinality.len(),
            },
            output_type,
        ))
    }

    /// Where a call that does not type-check was given a dynamic value, the
    /// error that says which cast to write; `error` otherwise.
    pub(super) fn dynamic_argument_error(
        &self,
        function: &str,
        positional: &[&Expression],
        named: &[ast::NamedArgument],
        error: NqlError,
        span: Span,
    ) -> NqlError {
        // Only the call's own errors: its arguments' keep theirs.
        if error.kind != ErrorKind::Annotation || error.span != span {
            return error;
        }
        if ["has_value", "entries", "kind"].contains(&function) {
            return error;
        }
        let built = |e: &&Expression| self.built.get(&e.id()).copied();
        let Some((position, argument)) = positional
            .iter()
            .enumerate()
            .find(|(_, e)| built(e).is_some_and(|n| is_dynamic(self.ty(n))))
        else {
            return error;
        };
        let name = written(argument).unwrap_or_else(|| "x".to_string());
        let scalar = self
            .functions
            .function(function)
            .and_then(Function::as_scalar);
        let (kind, target) = match &scalar {
            Some(scalar) => {
                // The parameter type here of a signature the other arguments
                // fit, `float` if there is one.
                let mut fitting: Vec<&PrimitiveType> = Vec::new();
                for signature in &scalar.signatures {
                    if signature.parameters.len() != positional.len() {
                        continue;
                    }
                    let types = signature.parameter_types();
                    let others_fit =
                        positional
                            .iter()
                            .zip(&types)
                            .enumerate()
                            .all(|(i, (e, t))| {
                                let Some(node) = built(e) else { return false };
                                if i == position || is_dynamic(self.ty(node)) {
                                    return true;
                                }
                                let element = element_kind(self.ty(node));
                                element.is_primitive(t)
                                    || self
                                        .type_catalog
                                        .implicit_conversion(
                                            element,
                                            &Kind::Primitive((*t).clone()),
                                        )
                                        .is_some()
                            });
                    if others_fit {
                        fitting.push(types[position]);
                    }
                }
                // The one type that fits, `float` where only numbers do.
                fitting.dedup();
                let numbers = |t: &&PrimitiveType| matches!(t.name(), "int" | "float");
                let target = match fitting.as_slice() {
                    [only] => Some(only.qualified_name().to_string()),
                    several if !several.is_empty() && several.iter().all(numbers) => {
                        Some("float".to_string())
                    }
                    _ => None,
                };
                let kind = if function
                    .chars()
                    .all(|c| c.is_ascii_alphabetic() || c == '_')
                    && !["and", "or", "not"].contains(&function)
                {
                    "function"
                } else {
                    "operator"
                };
                (kind, target)
            }
            None => {
                // What the call alone says of its argument.
                let target = match function {
                    "any" | "all" => Some("list(bool)".to_string()),
                    "sum" | "avg" => Some("list(float)".to_string()),
                    "count" | "single" => Some("list(dynamic)".to_string()),
                    "flatten" => Some("list(list(dynamic))".to_string()),
                    "group" => Some(match grouped_by(named) {
                        Some(fields) => format!("list(struct({fields}))"),
                        None => "list(…)".to_string(),
                    }),
                    // Cast value by value, as a `by:` key is.
                    "asc" | "desc" => Some("text".to_string()),
                    "sort" | "distinct" | "union" | "union_all" | "min" | "max" => {
                        // Another list the call gives says of what.
                        let other = positional.iter().find_map(|e| {
                            let ty = self.ty(built(e)?);
                            let element = element_kind(ty).as_primitive()?;
                            (!is_dynamic(ty)).then(|| element.qualified_name().to_string())
                        });
                        Some(format!("list({})", other.as_deref().unwrap_or("…")))
                    }
                    _ => None,
                };
                ("function", target)
            }
        };
        let cast = target.map_or_else(String::new, |target| {
            format!("; cast it, e.g. {name}::{target}")
        });
        annotation_error(
            format!("{kind} '{function}' takes no dynamic value{cast}"),
            span,
        )
    }

    /// The message for a filter whose predicate is a dynamic value.
    pub(super) fn dynamic_predicate_error(&self, predicate: &Expression) -> NqlError {
        let name = written(predicate).unwrap_or_else(|| "x".to_string());
        annotation_error(
            format!("filter predicate is a dynamic value; cast it, e.g. {name}::bool"),
            predicate.span(),
        )
    }
}

enum Mismatch {
    Levels,
    Other(String),
}

/// The type a cast of a value of `source` (None: `dynamic`) to `target` gives.
/// A list from a dynamic value gets a fresh alignment.
fn cast_type(source: Option<&NqlType>, target: &TypeValue) -> Result<NqlType, Mismatch> {
    let source = source.filter(|s| !matches!(s.kind, Kind::Primitive(_)) || !is_dynamic(s));
    if is_dynamic_primitive(&target.kind) {
        if source.is_some_and(|s| element_kind(s).as_primitive().is_some_and(|p| p.is_type())) {
            return Err(Mismatch::Other("no conversion from type to dynamic".into()));
        }
        return Ok(dynamic_type(target.optional));
    }
    let kind: Kind = match (&target.kind, source.map(|s| &s.kind)) {
        (TypeKind::List(item), None) => {
            let item = cast_type(None, item)?;
            NqlType::list(Alignment::minted(Minted::Dynamic), item, false).kind
        }
        (TypeKind::List(item), Some(Kind::List(list))) => {
            let item = cast_type(Some(&list.item), item)?;
            NqlType::list(list.alignment.clone(), item, false).kind
        }
        (TypeKind::Struct(fields), None) => {
            let mut defs = Vec::new();
            for (name, field) in fields {
                defs.push(FieldDef::new(name, cast_type(None, field)?));
            }
            NqlType::structure(defs, false).kind
        }
        (TypeKind::Struct(_), Some(Kind::Struct(_))) => {
            return Err(Mismatch::Other(
                "casts between struct types are not supported yet".into(),
            ))
        }
        (TypeKind::Primitive(p), None) => {
            if p.is_type() {
                return Err(Mismatch::Other("no conversion from dynamic to type".into()));
            }
            Kind::Primitive(p.clone())
        }
        _ => return Err(Mismatch::Levels),
    };
    Ok(NqlType {
        kind,
        optional: target.optional,
    })
}
