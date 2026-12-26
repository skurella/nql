//! Text functions. Each takes any type of the text family, such as a
//! package's `varchar(20)` or an enum, and gives `text`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use regex::Regex;

use crate::error::{ErrorKind, NqlError};
use crate::plan::functions::{
    derived_from, Argument, Call, DeriveSignature, Doc, Function, Parameter, ScalarFunction,
    ScalarKernel, Signature,
};
use crate::plan::node::{NodeId, NodeKind};
use crate::plan::ops::Operation;
use crate::types::cardinality::{Alignment, Axis, Cardinality, Minted};
use crate::types::domain::Domain;
use crate::types::element::{Kind, PrimitiveType};
use crate::types::ty::{cardinality_of, element_of, list_depth, strip, wrap, NqlType};
use crate::types::value::Value;

use super::types::{int, text};

pub(super) fn is_text(p: &PrimitiveType) -> bool {
    matches!(p.domain(), Domain::Text { .. } | Domain::OneOf(_))
}

/// An integer type whose values are `Value::Int`, as the kernels read them.
pub(crate) fn is_int(p: &PrimitiveType) -> bool {
    match p.domain() {
        Domain::Integer { min, max } => i64::try_from(*min).is_ok() && i64::try_from(*max).is_ok(),
        _ => false,
    }
}

fn str_of(value: &Value) -> &str {
    match value {
        Value::Text(text) => text,
        other => panic!("{other:?} is not a text"),
    }
}

fn int_of(value: &Value) -> i64 {
    match value {
        Value::Int(n) => *n,
        other => panic!("{other:?} is not an int"),
    }
}

fn text_value(text: impl Into<Arc<str>>) -> Value {
    Value::Text(text.into())
}

/// The range of the elements `from..to` of `length`, as Python's slice reads
/// them: a negative bound counts from the end, and bounds past either end are
/// clamped.
pub fn slice_range(length: usize, from: Option<i64>, to: Option<i64>) -> (usize, usize) {
    let clamp = |bound: i64| {
        let bound = i128::from(bound);
        let bound = if bound < 0 {
            bound + length as i128
        } else {
            bound
        };
        bound.clamp(0, length as i128) as usize
    };
    let from = from.map_or(0, clamp);
    let to = to.map_or(length, clamp);
    (from, to.max(from))
}

// --- Regexes -----------------------------------------------------------------

thread_local! {
    static REGEXES: RefCell<HashMap<String, Result<Regex, String>>> = RefCell::default();
}

fn with_regex<T>(pattern: &str, f: impl FnOnce(&Regex) -> T) -> Result<T, String> {
    REGEXES.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= 256 && !cache.contains_key(pattern) {
            cache.clear();
        }
        let regex = cache.entry(pattern.to_string()).or_insert_with(|| {
            Regex::new(pattern).map_err(|error| {
                let message = error.to_string();
                let reason = message.lines().last().unwrap_or("").trim().to_string();
                format!("invalid regex: {}", reason.trim_start_matches("error: "))
            })
        });
        match regex {
            Ok(regex) => Ok(f(regex)),
            Err(message) => Err(message.clone()),
        }
    })
}

fn check_regex(literals: &[Option<&Value>]) -> Result<(), String> {
    match literals.get(1) {
        Some(Some(Value::Text(pattern))) => with_regex(pattern, |_| ()),
        _ => Ok(()),
    }
}

// --- Kernels -----------------------------------------------------------------

fn lower(a: &[&Value]) -> Result<Value, String> {
    Ok(text_value(str_of(a[0]).to_lowercase()))
}

fn upper(a: &[&Value]) -> Result<Value, String> {
    Ok(text_value(str_of(a[0]).to_uppercase()))
}

fn trim(a: &[&Value]) -> Result<Value, String> {
    Ok(text_value(str_of(a[0]).trim()))
}

fn length(a: &[&Value]) -> Result<Value, String> {
    Ok(Value::Int(str_of(a[0]).chars().count() as i64))
}

fn contains(a: &[&Value]) -> Result<Value, String> {
    Ok(Value::Bool(str_of(a[0]).contains(str_of(a[1]))))
}

fn starts_with(a: &[&Value]) -> Result<Value, String> {
    Ok(Value::Bool(str_of(a[0]).starts_with(str_of(a[1]))))
}

fn ends_with(a: &[&Value]) -> Result<Value, String> {
    Ok(Value::Bool(str_of(a[0]).ends_with(str_of(a[1]))))
}

/// The most bytes a function builds in one text.
const MAX_TEXT: usize = 1 << 26;
const TOO_LONG: &str = "the text is too long";

fn replace(a: &[&Value]) -> Result<Value, String> {
    let (text, from, to) = (str_of(a[0]), str_of(a[1]), str_of(a[2]));
    let count = text.matches(from).count();
    if count.saturating_mul(to.len()).saturating_add(text.len()) > MAX_TEXT {
        return Err(TOO_LONG.to_string());
    }
    Ok(text_value(text.replace(from, to)))
}

fn slice(a: &[&Value]) -> Result<Value, String> {
    let chars: Vec<char> = str_of(a[0]).chars().collect();
    let to = a.get(2).map(|to| int_of(to));
    let (from, to) = slice_range(chars.len(), Some(int_of(a[1])), to);
    Ok(text_value(chars[from..to].iter().collect::<String>()))
}

fn matches(a: &[&Value]) -> Result<Value, String> {
    let text = str_of(a[0]);
    with_regex(str_of(a[1]), |regex| Value::Bool(regex.is_match(text)))
}

fn extract(a: &[&Value]) -> Result<Value, String> {
    let text = str_of(a[0]);
    with_regex(str_of(a[1]), |regex| {
        let Some(captures) = regex.captures(text) else {
            return Value::Null;
        };
        // The first group where the regex has one, else the whole match.
        let group = usize::from(regex.captures_len() > 1);
        captures
            .get(group)
            .map_or(Value::Null, |found| text_value(found.as_str()))
    })
}

fn concat(a: &[&Value]) -> Result<Value, String> {
    let total: usize = a.iter().map(|part| str_of(part).len()).sum();
    if total > MAX_TEXT {
        return Err(TOO_LONG.to_string());
    }
    Ok(text_value(
        a.iter().map(|part| str_of(part)).collect::<String>(),
    ))
}

// --- Declarations ------------------------------------------------------------

/// The names of `concat`'s parameters; a call gives from two of them.
const PARTS: [&str; 16] = [
    "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p",
];

fn text_of_one(
    p: &PrimitiveType,
    result: PrimitiveType,
    k: ScalarKernel,
) -> Signature<ScalarKernel> {
    Signature::new(&[("text", p.clone())], result, k)
}

fn text_and(
    types: &[&PrimitiveType],
    second: &'static str,
    result: PrimitiveType,
    kernel: ScalarKernel,
) -> Option<Signature<ScalarKernel>> {
    match types {
        [a, b] if is_text(a) && is_text(b) => Some(Signature::new(
            &[("text", (*a).clone()), (second, (*b).clone())],
            result,
            kernel,
        )),
        _ => None,
    }
}

fn concat_signature(types: &[PrimitiveType]) -> Signature<ScalarKernel> {
    let parameters: Vec<(&'static str, PrimitiveType)> =
        PARTS.iter().copied().zip(types.iter().cloned()).collect();
    Signature::new(&parameters, text(), concat)
}

fn declare(
    name: &str,
    signatures: Vec<Signature<ScalarKernel>>,
    derived: DeriveSignature,
    summary: &'static str,
    example: &'static str,
) -> ScalarFunction {
    let mut function = ScalarFunction::new(name, signatures, false);
    function.derived = Some(derived);
    function.doc = Some(Doc { summary, example });
    function
}

/// The scalar text functions.
pub fn scalar_functions() -> Vec<Arc<ScalarFunction>> {
    let bool_ = PrimitiveType::bool;
    let mut functions =
        vec![
        declare(
            "lower",
            vec![text_of_one(&text(), text(), lower)],
            |t| derived_from(match t {
                [a] if is_text(a) => Some(text_of_one(a, text(), lower)),
                _ => None,
            }),
            "The text in lower case.",
            r#"lower("Ada")"#,
        ),
        declare(
            "upper",
            vec![text_of_one(&text(), text(), upper)],
            |t| derived_from(match t {
                [a] if is_text(a) => Some(text_of_one(a, text(), upper)),
                _ => None,
            }),
            "The text in upper case.",
            r#"upper("Ada")"#,
        ),
        declare(
            "trim",
            vec![text_of_one(&text(), text(), trim)],
            |t| derived_from(match t {
                [a] if is_text(a) => Some(text_of_one(a, text(), trim)),
                _ => None,
            }),
            "The text without white space at either end.",
            r#"trim("  Ada ")"#,
        ),
        declare(
            "length",
            vec![text_of_one(&text(), int(), length)],
            |t| derived_from(match t {
                [a] if is_text(a) => Some(text_of_one(a, int(), length)),
                _ => None,
            }),
            "The number of characters of the text.",
            r#"length("Ada")"#,
        ),
        declare(
            "contains",
            vec![text_and(&[&text(), &text()], "part", bool_(), contains).unwrap()],
            |t| derived_from(text_and(t, "part", PrimitiveType::bool(), contains)),
            "Whether the text has the part in it.",
            r#"contains("Lovelace", "love")"#,
        ),
        declare(
            "starts_with",
            vec![text_and(&[&text(), &text()], "part", bool_(), starts_with).unwrap()],
            |t| derived_from(text_and(t, "part", PrimitiveType::bool(), starts_with)),
            "Whether the text starts with the part.",
            r#"starts_with("Lovelace", "Love")"#,
        ),
        declare(
            "ends_with",
            vec![text_and(&[&text(), &text()], "part", bool_(), ends_with).unwrap()],
            |t| derived_from(text_and(t, "part", PrimitiveType::bool(), ends_with)),
            "Whether the text ends with the part.",
            r#"ends_with("Lovelace", "lace")"#,
        ),
        declare(
            "matches",
            vec![text_and(&[&text(), &text()], "regex", bool_(), matches).unwrap()],
            |t| derived_from(text_and(t, "regex", PrimitiveType::bool(), matches)),
            "Whether the regex matches anywhere in the text.",
            r#"matches("CS101", "^[A-Z]+[0-9]+$")"#,
        ),
        declare(
            "extract",
            vec![text_and(&[&text(), &text()], "regex", text(), extract).unwrap()],
            |t| derived_from(text_and(t, "regex", text(), extract)),
            "The first group, or the whole match, of the regex in the text; null without a match.",
            r#"extract("CS101", "[0-9]+")"#,
        ),
        declare(
            "replace",
            vec![Signature::new(
                &[("text", text()), ("from", text()), ("to", text())],
                text(),
                replace as ScalarKernel,
            )],
            |t| derived_from(match t {
                [a, b, c] if t.iter().all(|t| is_text(t)) => Some(Signature::new(
                    &[("text", (*a).clone()), ("from", (*b).clone()), ("to", (*c).clone())],
                    text(),
                    replace,
                )),
                _ => None,
            }),
            "The text with each occurrence of `from` replaced by `to`.",
            r#"replace("a-b-c", "-", " ")"#,
        ),
        declare(
            "slice",
            vec![
                Signature::new(
                    &[("text", text()), ("from", int())],
                    text(),
                    slice as ScalarKernel,
                ),
                Signature::new(
                    &[("text", text()), ("from", int()), ("to", int())],
                    text(),
                    slice as ScalarKernel,
                ),
            ],
            |t| derived_from(match t {
                [a, b] if is_text(a) && is_int(b) => Some(Signature::new(
                    &[("text", (*a).clone()), ("from", (*b).clone())],
                    text(),
                    slice,
                )),
                [a, b, c] if is_text(a) && is_int(b) && is_int(c) => Some(Signature::new(
                    &[("text", (*a).clone()), ("from", (*b).clone()), ("to", (*c).clone())],
                    text(),
                    slice,
                )),
                _ => None,
            }),
            "The characters from `from` up to `to`; negative positions count from the end.",
            r#"slice("Lovelace", 0, 4)"#,
        ),
        declare(
            "concat",
            (2..=PARTS.len())
                .map(|count| concat_signature(&vec![text(); count]))
                .collect(),
            |t| {
                let fits = (2..=PARTS.len()).contains(&t.len()) && t.iter().all(|t| is_text(t));
                let types: Vec<PrimitiveType> = t.iter().map(|t| (*t).clone()).collect();
                derived_from(fits.then(|| concat_signature(&types)))
            },
            "The texts one after another.",
            r#"concat("Ada", " ", "Lovelace")"#,
        ),
    ];
    for function in &mut functions {
        match function.name.as_str() {
            "extract" => {
                function.optional_result = true;
                function.check_literals = Some(check_regex);
            }
            "matches" => function.check_literals = Some(check_regex),
            _ => {}
        }
    }
    functions.into_iter().map(Arc::new).collect()
}

// --- split and join ----------------------------------------------------------

fn annotation_error(message: impl Into<String>, call: &dyn Call) -> NqlError {
    NqlError::new(ErrorKind::Annotation, message, call.span())
}

fn is_text_type(ty: &NqlType) -> bool {
    matches!(&element_of(ty).kind, Kind::Primitive(p) if is_text(p))
}

/// `split(text, sep)`: a list per value, so not a scalar function; its
/// arguments pair as a scalar function's do.
pub struct SplitFunction {
    parameters: Vec<Parameter>,
}

impl SplitFunction {
    #[allow(clippy::new_without_default)]
    pub fn new() -> SplitFunction {
        SplitFunction {
            parameters: vec![
                Parameter::positional("text", None),
                Parameter::positional("sep", None),
            ],
        }
    }
}

impl Function for SplitFunction {
    fn name(&self) -> &str {
        "split"
    }

    fn signatures_parameters(&self) -> Vec<&[Parameter]> {
        vec![&self.parameters]
    }

    fn doc(&self) -> Option<Doc> {
        Some(Doc {
            summary: "The list of the parts of the text between occurrences of `sep`.",
            example: r#"split("a,b,c", ",")"#,
        })
    }

    fn build(self: Arc<Self>, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let value = call.argument("text")?;
        let sep = call.argument("sep")?;
        let arguments: [Argument; 2] = [value, sep];
        for argument in arguments {
            if !is_text_type(call.plan().ty(argument.node)) {
                return Err(annotation_error(
                    "function 'split' not supported for these types",
                    call,
                ));
            }
        }

        // At most one argument is a list in each row of `K`; the other is
        // paired with its rows.
        let context = call.context();
        let lists: Vec<NodeId> = arguments
            .iter()
            .map(|a| a.node)
            .filter(|node| list_depth(call.plan().ty(*node)) > context.len())
            .collect();
        let (nodes, cardinality): (Vec<NodeId>, Cardinality) = match lists.as_slice() {
            [] => (arguments.iter().map(|a| a.node).collect(), context),
            [donor] => {
                let donor = *donor;
                let nodes = arguments
                    .iter()
                    .map(|a| call.lift(a.node, donor, a.span))
                    .collect();
                (nodes, cardinality_of(call.plan().ty(donor)))
            }
            _ => {
                return Err(annotation_error(
                    "function 'split' cannot be applied between two lists",
                    call,
                ))
            }
        };
        let optional = nodes
            .iter()
            .any(|node| element_of(call.plan().ty(*node)).optional);
        let parts = NqlType::list(
            Alignment::minted(Minted::Rows),
            NqlType::new(text(), false),
            optional,
        );
        let depth = cardinality.len();
        Ok(call.add(
            NodeKind::Apply {
                operation: Operation::Split,
                arguments: nodes,
                depth,
            },
            wrap(parts, &cardinality),
        ))
    }
}

/// `join(list, sep)`: one text per list, per row of the context `K`.
pub struct JoinFunction {
    parameters: Vec<Parameter>,
}

impl JoinFunction {
    #[allow(clippy::new_without_default)]
    pub fn new() -> JoinFunction {
        JoinFunction {
            parameters: vec![
                Parameter::positional("list", None),
                Parameter::positional("sep", None),
            ],
        }
    }
}

impl Function for JoinFunction {
    fn name(&self) -> &str {
        "join"
    }

    fn signatures_parameters(&self) -> Vec<&[Parameter]> {
        vec![&self.parameters]
    }

    fn doc(&self) -> Option<Doc> {
        Some(Doc {
            summary: "The texts of the list, `sep` between them; null elements are left out.",
            example: r#"join(["a", "b"], ", ")"#,
        })
    }

    fn build(self: Arc<Self>, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let list = call.argument("list")?.node;
        let sep = call.argument("sep")?.node;
        let context: Cardinality = call.context();
        let list_type = call.plan().ty(list).clone();
        let sep_type = call.plan().ty(sep).clone();
        if list_depth(&list_type) != context.len() + 1 || !is_text_type(&list_type) {
            return Err(annotation_error("'join' takes a list of texts", call));
        }
        if list_depth(&sep_type) != context.len() || !is_text_type(&sep_type) {
            return Err(annotation_error(
                "'join' takes one text to put between the elements",
                call,
            ));
        }
        let list_axis: &Axis = &cardinality_of(&list_type)[context.len()];
        let optional = list_axis.optional || strip(&sep_type, context.len()).optional;
        let depth = context.len();
        Ok(call.add(
            NodeKind::Apply {
                operation: Operation::Join,
                arguments: vec![list, sep],
                depth,
            },
            wrap(NqlType::new(text(), optional), &context),
        ))
    }
}
