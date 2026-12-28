//! The aggregates of `python/nql/functions/default_catalog.py` (`count`,
//! `single`, `sum`, `min`, `max`, `avg`, `any`, `all`), and the declarations
//! they are made with (`ScalarAggregateFunction`, `CountFunction`,
//! `SingleFunction` of `declarations.py`).

use std::sync::Arc;

use crate::plan::catalog::TypeCatalog;
use crate::plan::functions::{
    Aggregate, AggregateKernel, AggregateSignature, NoSignature, Parameter, Signature,
    check_signatures, choose_signature,
};
use crate::stdlib::types::{float, int};
use crate::stdlib::{bool_of, float_of, int_of};
use crate::types::nql_type::{Kind, NqlType, PrimitiveType};
use crate::types::value::{Scalar, Value, error_among};

type KernelResult = Result<Value, String>;

/// The name of every aggregate's parameter.
const OPERAND: &str = "operand";

fn primitive_type(primitive: &PrimitiveType, optional: bool) -> NqlType {
    NqlType {
        kind: Kind::Primitive(primitive.clone()),
        optional,
    }
}

// --- Declarations ------------------------------------------------------------

/// An aggregate declared by signatures: it takes a list of scalar elements
/// that are not optional, and each signature declares one element type it
/// takes. `optional_result` says whether the result may be null (`min` of an
/// empty list).
#[derive(Debug)]
pub struct ScalarAggregate {
    name: String,
    signatures: Vec<Signature<AggregateKernel>>,
    optional_result: bool,
    takes_error_elements: bool,
}

impl ScalarAggregate {
    pub fn new(
        name: &str,
        signatures: Vec<Signature<AggregateKernel>>,
        optional_result: bool,
        takes_error_elements: bool,
    ) -> ScalarAggregate {
        check_signatures(name, &signatures, 1, Some(1));
        for signature in &signatures {
            let parameter = signature.parameters[0].name;
            assert!(
                parameter == OPERAND,
                "{name}: signature names '{parameter}', not '{OPERAND}'"
            );
        }
        ScalarAggregate {
            name: name.to_string(),
            signatures,
            optional_result,
            takes_error_elements,
        }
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
        type_catalog: &dyn TypeCatalog,
    ) -> Result<AggregateSignature, String> {
        let name = &self.name;
        // The declared signature for the element type, with the fewest
        // implicit conversions.
        let kinds = [element.element_kind()];
        let declared = match choose_signature(&self.signatures, &kinds, type_catalog) {
            Ok(choice) => &self.signatures[choice.index],
            Err(NoSignature::NoneFits) => {
                return Err(format!("aggregate '{name}' not supported for this type"));
            }
            Err(NoSignature::Tie) => {
                return Err(format!(
                    "aggregate '{name}' is ambiguous for this type: \
                     several signatures need the same number of conversions"
                ));
            }
        };

        // Each element is a scalar that is not optional.
        if element.depth() > 0 {
            return Err(format!(
                "aggregate '{name}' takes a list of scalar elements, but each element here \
                 is a list; flatten first: {name}(flatten(...))"
            ));
        }
        if element.optional {
            return Err(format!(
                "aggregate '{name}' takes a list of elements that are not optional"
            ));
        }

        let element = primitive_type(&declared.parameters[0].param_type, false);
        let result = primitive_type(&declared.result, self.optional_result);
        let kernel = declared.kernel;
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
#[derive(Debug)]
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
        _type_catalog: &dyn TypeCatalog,
    ) -> Result<AggregateSignature, String> {
        Ok(AggregateSignature {
            element: element.clone(),
            result: primitive_type(&self.result, false),
            kernel: self.kernel,
            declared_by: self,
        })
    }
}

/// `single`, which gives its one element, whatever it is, a list included:
/// its signature for an element takes that element and gives it.
#[derive(Debug)]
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
        _type_catalog: &dyn TypeCatalog,
    ) -> Result<AggregateSignature, String> {
        Ok(AggregateSignature {
            element: element.clone(),
            result: element.clone(),
            kernel: self.kernel,
            declared_by: self,
        })
    }
}

// --- Folds -------------------------------------------------------------------

fn count(values: &[Value]) -> KernelResult {
    Ok(Value::Scalar(Scalar::Int(values.len() as i64)))
}

/// The one element, whatever it is, an error value included.
fn single(values: &[Value]) -> KernelResult {
    match values {
        [value] => Ok(value.clone()),
        _ => Err(format!(
            "single needs exactly one element, got {} elements",
            values.len()
        )),
    }
}

/// Added in 128 bits, so that only the final sum is checked, as in Python.
fn sum_int(values: &[Value]) -> KernelResult {
    let total: i128 = values.iter().map(|v| i128::from(int_of(v))).sum();
    match i64::try_from(total) {
        Ok(total) => Ok(Value::Scalar(Scalar::Int(total))),
        Err(_) => Err("integer overflow".to_string()),
    }
}

/// The sum from `0.0`, one addition at a time, left to right: Python's `sum`
/// of floats compensates for rounding, which would change results.
fn float_total(values: &[Value]) -> f64 {
    values
        .iter()
        .fold(0.0, |total, value| total + float_of(value))
}

fn sum_float(values: &[Value]) -> KernelResult {
    Ok(Value::Scalar(Scalar::Float(float_total(values))))
}

fn avg(values: &[Value]) -> KernelResult {
    if values.is_empty() {
        return Ok(Value::Null);
    }
    let average = float_total(values) / values.len() as f64;
    Ok(Value::Scalar(Scalar::Float(average)))
}

/// Python's `min` and `max`: the first of equal elements; a later element
/// replaces the current one only when it `beats` it, so NaN follows the order
/// of the list. Null of an empty list.
fn extreme<T: Copy>(
    values: &[Value],
    read: fn(&Value) -> T,
    beats: fn(&T, &T) -> bool,
    scalar: fn(T) -> Scalar,
) -> KernelResult {
    let best = values
        .iter()
        .map(read)
        .reduce(|best, x| if beats(&x, &best) { x } else { best });
    Ok(best.map_or(Value::Null, |best| Value::Scalar(scalar(best))))
}

fn min_int(values: &[Value]) -> KernelResult {
    extreme(values, int_of, i64::lt, Scalar::Int)
}

fn min_float(values: &[Value]) -> KernelResult {
    extreme(values, float_of, f64::lt, Scalar::Float)
}

fn max_int(values: &[Value]) -> KernelResult {
    extreme(values, int_of, i64::gt, Scalar::Int)
}

fn max_float(values: &[Value]) -> KernelResult {
    extreme(values, float_of, f64::gt, Scalar::Float)
}

/// `any` (`deciding` true) or `all` (`deciding` false): the elements joined
/// by `or` or `and`, so an element equal to `deciding` decides even where
/// another element is an error value.
fn fold_logical(values: &[Value], deciding: bool) -> KernelResult {
    let decided = Value::Scalar(Scalar::Bool(deciding));
    if values.contains(&decided) {
        return Ok(decided);
    }
    if let Some(error) = error_among(values) {
        return Ok(Value::Error(error.clone()));
    }
    for value in values {
        bool_of(value);
    }
    Ok(Value::Scalar(Scalar::Bool(!deciding)))
}

fn any(values: &[Value]) -> KernelResult {
    fold_logical(values, true)
}

fn all(values: &[Value]) -> KernelResult {
    fold_logical(values, false)
}

// --- The aggregates ----------------------------------------------------------

fn signature(
    parameter: PrimitiveType,
    result: PrimitiveType,
    kernel: AggregateKernel,
) -> Signature<AggregateKernel> {
    Signature {
        parameters: vec![Parameter::positional(OPERAND, parameter)],
        result,
        kernel,
    }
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

/// `any` or `all`, which get error elements.
fn quantifier(name: &str, kernel: AggregateKernel) -> ScalarAggregate {
    let signature = signature(PrimitiveType::Bool, PrimitiveType::Bool, kernel);
    ScalarAggregate::new(name, vec![signature], false, true)
}

/// Every aggregate, in the order of `LIST_FUNCTIONS`.
pub fn aggregates() -> Vec<Arc<dyn Aggregate>> {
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
        Arc::new(ScalarAggregate::new(
            "sum",
            same_numeric(sum_int, sum_float),
            false,
            false,
        )),
        Arc::new(ScalarAggregate::new(
            "min",
            same_numeric(min_int, min_float),
            true,
            false,
        )),
        Arc::new(ScalarAggregate::new(
            "max",
            same_numeric(max_int, max_float),
            true,
            false,
        )),
        // A list of ints gets an implicit cast to float.
        Arc::new(ScalarAggregate::new(
            "avg",
            vec![signature(float(), float(), avg)],
            true,
            false,
        )),
        Arc::new(quantifier("any", any)),
        Arc::new(quantifier("all", all)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stdlib::tests_data::FLOAT_LISTS;
    use crate::stdlib::types::type_catalog;
    use crate::types::alignment::{Alignment, Minted, Origin};
    use crate::types::cardinality::Axis;
    use crate::types::nql_type::{FieldDef, StructType};
    use crate::types::value::ErrorValue;

    fn scalar(name: &str) -> NqlType {
        primitive_type(&PrimitiveType::from_name(name), false)
    }

    fn optional(name: &str) -> NqlType {
        primitive_type(&PrimitiveType::from_name(name), true)
    }

    fn listed(item: NqlType, levels: usize) -> NqlType {
        let axis = || Axis {
            alignment: Alignment::new(Origin::Minted(Minted::Rows)),
            optional: false,
        };
        let axes: Vec<Axis> = (0..levels).map(|_| axis()).collect();
        item.wrap(&axes)
    }

    fn aggregate(name: &str) -> Arc<dyn Aggregate> {
        let mut aggregates = aggregates().into_iter();
        aggregates.find(|a| a.name() == name).unwrap()
    }

    fn signature_for(name: &str, element: &NqlType) -> Result<AggregateSignature, String> {
        aggregate(name).signature_for(element, &type_catalog())
    }

    /// The kernel `name` has for elements of `element`, applied.
    fn fold(name: &str, element: &str, values: &[Value]) -> KernelResult {
        (signature_for(name, &scalar(element)).unwrap().kernel)(values)
    }

    fn int_value(n: i64) -> Value {
        Value::Scalar(Scalar::Int(n))
    }

    fn float_value(x: f64) -> Value {
        Value::Scalar(Scalar::Float(x))
    }

    fn bool_value(b: bool) -> Value {
        Value::Scalar(Scalar::Bool(b))
    }

    fn error_value(message: &str) -> Value {
        Value::Error(ErrorValue {
            message: message.into(),
        })
    }

    #[test]
    fn a_signature_has_the_element_it_takes_and_the_result() {
        let cases = [
            // (aggregate, element, the element taken, result)
            ("sum", "int", scalar("int"), scalar("int")),
            ("sum", "float", scalar("float"), scalar("float")),
            ("min", "float", scalar("float"), optional("float")),
            ("max", "int", scalar("int"), optional("int")),
            // `avg` of ints converts them to floats.
            ("avg", "int", scalar("float"), optional("float")),
            ("avg", "float", scalar("float"), optional("float")),
            ("any", "bool", scalar("bool"), scalar("bool")),
            ("all", "bool", scalar("bool"), scalar("bool")),
        ];

        for (name, element, taken, result) in cases {
            let signature = signature_for(name, &scalar(element)).unwrap();

            assert_eq!(signature.element, taken, "{name} of {element}");
            assert_eq!(signature.result, result, "{name} of {element}");
            assert_eq!(signature.declared_by.name(), name);
        }
    }

    #[test]
    fn count_and_single_take_any_element() {
        let element = listed(optional("text"), 2);

        let count = signature_for("count", &element).unwrap();
        let single = signature_for("single", &element).unwrap();

        assert_eq!(count.element, element);
        assert_eq!(count.result, scalar("int"));
        assert_eq!(single.element, element);
        assert_eq!(single.result, element);
    }

    #[test]
    fn a_signature_is_refused_with_a_message() {
        let message = |name: &str, element: NqlType| signature_for(name, &element).unwrap_err();
        let struct_type = NqlType {
            kind: Kind::Struct(StructType {
                fields: vec![FieldDef {
                    name: "x".to_string(),
                    field_type: scalar("int"),
                }],
            }),
            optional: false,
        };

        assert_eq!(
            message("sum", scalar("text")),
            "aggregate 'sum' not supported for this type"
        );
        assert_eq!(
            message("avg", scalar("bool")),
            "aggregate 'avg' not supported for this type"
        );
        assert_eq!(
            message("max", struct_type),
            "aggregate 'max' not supported for this type"
        );
        assert_eq!(
            message("sum", listed(scalar("int"), 1)),
            "aggregate 'sum' takes a list of scalar elements, but each element here is a \
             list; flatten first: sum(flatten(...))"
        );
        assert_eq!(
            message("min", optional("int")),
            "aggregate 'min' takes a list of elements that are not optional"
        );
        // That the element is a list is found first.
        assert_eq!(
            message("any", listed(optional("bool"), 1)),
            "aggregate 'any' takes a list of scalar elements, but each element here is a \
             list; flatten first: any(flatten(...))"
        );
    }

    #[test]
    fn only_count_single_any_and_all_get_error_elements() {
        for aggregate in aggregates() {
            let gets = ["count", "single", "any", "all"].contains(&aggregate.name());

            assert_eq!(
                aggregate.takes_error_elements(),
                gets,
                "{}",
                aggregate.name()
            );
        }
    }

    #[test]
    fn count_and_single() {
        let values = [Value::Null, error_value("x"), int_value(1)];

        assert_eq!(fold("count", "int", &values), Ok(int_value(3)));
        assert_eq!(fold("count", "int", &[]), Ok(int_value(0)));
        assert_eq!(fold("single", "int", &[int_value(4)]), Ok(int_value(4)));
        assert_eq!(
            fold("single", "int", &[error_value("x")]),
            Ok(error_value("x"))
        );
        assert_eq!(
            fold("single", "int", &[]),
            Err("single needs exactly one element, got 0 elements".to_string())
        );
        assert_eq!(
            fold("single", "int", &values),
            Err("single needs exactly one element, got 3 elements".to_string())
        );
    }

    #[test]
    fn int_folds() {
        let xs = [3, -1, 7, 7, 2].map(int_value);

        assert_eq!(fold("sum", "int", &xs), Ok(int_value(18)));
        assert_eq!(fold("sum", "int", &[]), Ok(int_value(0)));
        assert_eq!(fold("min", "int", &xs), Ok(int_value(-1)));
        assert_eq!(fold("max", "int", &xs), Ok(int_value(7)));
        assert_eq!(fold("min", "int", &[]), Ok(Value::Null));
        assert_eq!(fold("max", "int", &[]), Ok(Value::Null));
    }

    #[test]
    fn only_the_final_int_sum_is_checked() {
        let sum = |ns: &[i64]| {
            let values: Vec<Value> = ns.iter().copied().map(int_value).collect();
            fold("sum", "int", &values)
        };
        let overflow = Err("integer overflow".to_string());

        assert_eq!(sum(&[i64::MAX, 1]), overflow);
        assert_eq!(sum(&[i64::MAX, 1, -1]), Ok(int_value(i64::MAX)));
        assert_eq!(sum(&[i64::MAX, 1, 1, -1]), overflow);
        assert_eq!(sum(&[(1 << 53) + 1]), Ok(int_value((1 << 53) + 1)));
    }

    #[test]
    fn float_folds_match_python() {
        for (elements, sum, min, max, average) in FLOAT_LISTS {
            let values: Vec<Value> = elements
                .iter()
                .map(|bits| float_value(f64::from_bits(*bits)))
                .collect();
            let cases = [
                ("sum", Some(*sum)),
                ("min", *min),
                ("max", *max),
                ("avg", *average),
            ];

            for (name, expected) in cases {
                let actual = fold(name, "float", &values).unwrap();

                match expected.map(f64::from_bits) {
                    None => assert_eq!(actual, Value::Null, "{name} {elements:x?}"),
                    // The bits of a NaN are the platform's.
                    Some(x) if x.is_nan() => assert!(float_of(&actual).is_nan()),
                    Some(x) => assert_eq!(actual, float_value(x), "{name} {elements:x?}"),
                }
            }
        }
    }

    #[test]
    fn any_and_all_are_three_valued() {
        let t = bool_value(true);
        let f = bool_value(false);
        let e = error_value("boom");
        let any = |values: &[Value]| fold("any", "bool", values).unwrap();
        let all = |values: &[Value]| fold("all", "bool", values).unwrap();

        assert_eq!(any(&[]), f);
        assert_eq!(all(&[]), t);
        assert_eq!(any(&[f.clone(), t.clone()]), t);
        assert_eq!(any(&[e.clone(), t.clone()]), t);
        assert_eq!(any(&[e.clone(), f.clone()]), e);
        assert_eq!(any(&[f.clone(), f.clone()]), f);
        assert_eq!(all(&[t.clone(), f.clone(), e.clone()]), f);
        assert_eq!(all(&[t.clone(), e.clone()]), e);
        assert_eq!(all(&[t.clone(), t.clone()]), t);
    }
}
