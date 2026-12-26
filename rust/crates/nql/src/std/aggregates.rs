//! The aggregates of `python/nql/functions/default_catalog.py` (`count`, `single`,
//! `sum`, `min`, `max`, `avg`, `any`, `all`) and the declarations they are
//! made with (`ScalarAggregateFunction`, `CountFunction`, `SingleFunction` of
//! `declarations.py`).

use std::cmp::Ordering;
use std::sync::Arc;

use crate::plan::catalog::TypeCatalog;
use crate::plan::derive::is_reference;
use crate::plan::functions::{
    check_signatures, choose_signature, is_opaque, no_order, Aggregate, AggregateKernel,
    AggregateSignature, Fold, NoSignature, Signature,
};
use crate::types::element::PrimitiveType;
use crate::types::order::compare_present;
use crate::types::ty::{element_kind, element_of, list_depth, NqlType};
use crate::types::value::Value;

use super::derived::{self, DeriveFold};
use super::types::{float, int};

type KernelResult = Result<Value, String>;

// --- Declarations -------------------------------------------------------------

/// An aggregate declared by signatures: it takes a list of scalar elements
/// and acts on those that are present; each signature declares one element
/// type it takes. `optional_result` says whether the result may be null (`min` of an
/// empty list).
#[derive(Clone, Debug)]
pub struct ScalarAggregate {
    pub name: String,
    pub signatures: Vec<Signature<AggregateKernel>>,
    pub optional_result: bool,
    pub takes_error_elements: bool,
    /// For element types that are not the reference's, or that no signature
    /// takes.
    pub derived: Option<DeriveFold>,
}

impl ScalarAggregate {
    pub fn new(
        name: &str,
        signatures: Vec<Signature<AggregateKernel>>,
        optional_result: bool,
        takes_error_elements: bool,
    ) -> ScalarAggregate {
        check_signatures(name, &signatures, 1, Some(1));
        ScalarAggregate {
            name: name.to_string(),
            signatures,
            optional_result,
            takes_error_elements,
            derived: None,
        }
    }

    pub fn with_derived(mut self, derive: DeriveFold) -> ScalarAggregate {
        self.derived = Some(derive);
        self
    }
}

impl Aggregate for ScalarAggregate {
    fn name(&self) -> &str {
        &self.name
    }

    fn takes_error_elements(&self) -> bool {
        self.takes_error_elements
    }

    fn signature_for(
        self: Arc<Self>,
        element: &NqlType,
        types: &dyn TypeCatalog,
    ) -> Result<AggregateSignature, String> {
        // The declared signature for the element type, with the fewest
        // implicit conversions, or else the derived one.
        let primitive = element_kind(element).as_primitive();
        let reference = primitive.is_some_and(is_reference);
        let derive = self.derived.filter(|_| primitive.is_some());
        let mut declared = None;
        if reference || derive.is_none() {
            match choose_signature(&self.signatures, &[element_kind(element)], types) {
                Ok(choice) => declared = Some(&self.signatures[choice.index]),
                Err(NoSignature::NoneFits) => {}
                Err(NoSignature::Tie) => {
                    return Err(format!(
                        "aggregate '{}' is ambiguous for this type: several signatures need the \
                         same number of conversions",
                        self.name
                    ));
                }
            }
        }
        let (parameter, result, kernel) = match declared {
            Some(declared) => {
                let kernel = declared.kernel;
                (
                    declared.parameter_types()[0].clone(),
                    declared.result.clone(),
                    Fold::new(kernel),
                )
            }
            None => {
                let derived = primitive.and_then(|p| {
                    let (result, fold) = derive.and_then(|derive| derive(p))?;
                    Some((p.clone(), result, fold))
                });
                let orders = matches!(&*self.name, "min" | "max");
                derived.ok_or_else(|| match primitive {
                    Some(p) if orders && is_opaque(p) => no_order(p),
                    Some(p) if !reference => {
                        format!("aggregate '{}' takes no {}", self.name, p.qualified_name())
                    }
                    _ => format!("aggregate '{}' not supported for this type", self.name),
                })?
            }
        };
        // Each element is a scalar that is not optional.
        if list_depth(element) > 0 {
            return Err(format!(
                "aggregate '{name}' takes a list of scalar elements, but each element here is \
                 a list; flatten first: {name}(flatten(...))",
                name = self.name
            ));
        }
        // Elements that are null are left out, as steps skip them.
        let optional = element_of(element).optional;
        let kernel = if optional {
            Fold::new(move |values: &[Value]| {
                let present = values.iter().filter(|v| !matches!(v, Value::Null));
                kernel.call(&present.cloned().collect::<Vec<_>>())
            })
        } else {
            kernel
        };
        let element = NqlType::primitive(&parameter, optional);
        let result = NqlType::primitive(&result, self.optional_result);
        Ok(AggregateSignature {
            declared_by: self,
            element,
            result,
            kernel,
        })
    }
}

/// `count`, which counts any elements, lists, structs and null ones
/// included: its signature for an element takes that element and gives
/// `result`, which is never null.
#[derive(Clone, Debug)]
pub struct Count {
    pub name: String,
    pub result: PrimitiveType,
    pub kernel: AggregateKernel,
    pub takes_error_elements: bool,
}

impl Aggregate for Count {
    fn name(&self) -> &str {
        &self.name
    }

    fn takes_error_elements(&self) -> bool {
        self.takes_error_elements
    }

    fn signature_for(
        self: Arc<Self>,
        element: &NqlType,
        _types: &dyn TypeCatalog,
    ) -> Result<AggregateSignature, String> {
        Ok(AggregateSignature {
            result: NqlType::primitive(&self.result, false),
            kernel: Fold::new(self.kernel),
            element: element.clone(),
            declared_by: self,
        })
    }
}

/// `single`, which gives its one element, whatever it is, a list included:
/// its signature for an element takes that element and gives it.
#[derive(Clone, Debug)]
pub struct Single {
    pub name: String,
    pub kernel: AggregateKernel,
    pub takes_error_elements: bool,
}

impl Aggregate for Single {
    fn name(&self) -> &str {
        &self.name
    }

    fn takes_error_elements(&self) -> bool {
        self.takes_error_elements
    }

    fn signature_for(
        self: Arc<Self>,
        element: &NqlType,
        _types: &dyn TypeCatalog,
    ) -> Result<AggregateSignature, String> {
        Ok(AggregateSignature {
            kernel: Fold::new(self.kernel),
            element: element.clone(),
            result: element.clone(),
            declared_by: self,
        })
    }
}

// --- Folds ------------------------------------------------------------------------

pub fn count(values: &[Value]) -> KernelResult {
    Ok(Value::Int(values.len() as i64))
}

/// The one element, whatever it is, an error value included.
pub fn single(values: &[Value]) -> KernelResult {
    match values {
        [value] => Ok(value.clone()),
        _ => Err(format!(
            "single needs exactly one element, got {} elements",
            values.len()
        )),
    }
}

fn int_elements(values: &[Value]) -> impl Iterator<Item = i64> + '_ {
    values.iter().map(|value| match value {
        Value::Int(n) => *n,
        other => panic!("{other:?} is not a value of int"),
    })
}

fn float_elements(values: &[Value]) -> impl Iterator<Item = f64> + '_ {
    values.iter().map(|value| match value {
        Value::Float(x) => *x,
        other => panic!("{other:?} is not a value of float"),
    })
}

/// Left to right from `0`; only the final sum is checked.
pub fn sum_int(values: &[Value]) -> KernelResult {
    let mut total: i128 = 0;
    for n in int_elements(values) {
        total += i128::from(n);
    }
    i64::try_from(total)
        .map(Value::Int)
        .map_err(|_| "integer overflow".to_string())
}

/// Left to right from `0.0`, one addition at a time: Python's `sum` of
/// floats compensates for rounding, which would change results.
pub fn sum_float(values: &[Value]) -> KernelResult {
    let mut total = 0.0;
    for x in float_elements(values) {
        total += x;
    }
    Ok(Value::Float(total))
}

/// The first of the least (`wanted` `Less`) or greatest floats, in the one
/// order of values: NaN is after every other float.
fn extreme(values: &[Value], wanted: Ordering) -> Value {
    let found = values.iter().reduce(|current, value| {
        if compare_present(value, current) == wanted {
            value
        } else {
            current
        }
    });
    found.cloned().unwrap_or(Value::Null)
}

/// The first of equal elements.
pub fn min_int(values: &[Value]) -> KernelResult {
    Ok(int_elements(values)
        .reduce(|current, n| if n < current { n } else { current })
        .map_or(Value::Null, Value::Int))
}

pub fn min_float(values: &[Value]) -> KernelResult {
    Ok(extreme(values, Ordering::Less))
}

pub fn max_int(values: &[Value]) -> KernelResult {
    Ok(int_elements(values)
        .reduce(|current, n| if n > current { n } else { current })
        .map_or(Value::Null, Value::Int))
}

pub fn max_float(values: &[Value]) -> KernelResult {
    Ok(extreme(values, Ordering::Greater))
}

/// The sum from `0.0`, left to right, divided by the count.
pub fn avg(values: &[Value]) -> KernelResult {
    if values.is_empty() {
        return Ok(Value::Null);
    }
    let mut total = 0.0;
    for x in float_elements(values) {
        total += x;
    }
    Ok(Value::Float(total / values.len() as f64))
}

/// `any` (`deciding` true) or `all` (`deciding` false): the elements joined
/// by `or` or `and`, so an element equal to `deciding` decides even where
/// another element is an error value.
pub fn fold_logical(values: &[Value], deciding: bool) -> KernelResult {
    if values.contains(&Value::Bool(deciding)) {
        return Ok(Value::Bool(deciding));
    }
    if let Some(error) = values.iter().find(|v| matches!(v, Value::Error(_))) {
        return Ok(error.clone());
    }
    for value in values {
        assert!(
            matches!(value, Value::Bool(_)),
            "{value:?} is not a value of bool"
        );
    }
    Ok(Value::Bool(!deciding))
}

pub fn any(values: &[Value]) -> KernelResult {
    fold_logical(values, true)
}

pub fn all(values: &[Value]) -> KernelResult {
    fold_logical(values, false)
}

// --- The aggregates ---------------------------------------------------------------

fn signature(
    parameter: PrimitiveType,
    result: PrimitiveType,
    kernel: AggregateKernel,
) -> Signature<AggregateKernel> {
    Signature::new(&[("operand", parameter)], result, kernel)
}

/// A list of ints gives an int, a list of floats a float.
fn same_numeric(
    int_kernel: AggregateKernel,
    float_kernel: AggregateKernel,
) -> Vec<Signature<AggregateKernel>> {
    vec![
        signature(int(), int(), int_kernel),
        signature(float(), float(), float_kernel),
    ]
}

/// Every aggregate, in the order of `LIST_FUNCTIONS`.
pub fn aggregates() -> Vec<Arc<dyn Aggregate>> {
    let bool_primitive = PrimitiveType::bool;
    vec![
        Arc::new(Count {
            name: "count".to_string(),
            result: int(),
            kernel: count,
            takes_error_elements: true,
        }),
        Arc::new(Single {
            name: "single".to_string(),
            kernel: single,
            takes_error_elements: true,
        }),
        Arc::new(
            ScalarAggregate::new("sum", same_numeric(sum_int, sum_float), false, false)
                .with_derived(derived::sum),
        ),
        Arc::new(
            ScalarAggregate::new("min", same_numeric(min_int, min_float), true, false)
                .with_derived(derived::min),
        ),
        Arc::new(
            ScalarAggregate::new("max", same_numeric(max_int, max_float), true, false)
                .with_derived(derived::max),
        ),
        // A list of ints gets an implicit cast to float.
        Arc::new(
            ScalarAggregate::new("avg", vec![signature(float(), float(), avg)], true, false)
                .with_derived(derived::avg),
        ),
        Arc::new(
            ScalarAggregate::new(
                "any",
                vec![signature(bool_primitive(), bool_primitive(), any)],
                false,
                true,
            )
            .with_derived(derived::any),
        ),
        Arc::new(
            ScalarAggregate::new(
                "all",
                vec![signature(bool_primitive(), bool_primitive(), all)],
                false,
                true,
            )
            .with_derived(derived::all),
        ),
    ]
}
