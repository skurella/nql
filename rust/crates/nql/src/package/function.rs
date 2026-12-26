//! The functions a package adds to the language.

use crate::plan::functions::{Doc, ScalarFunction, ScalarKernel, Signature};
use crate::types::element::PrimitiveType;

/// A scalar function `name` of parameters and a result of these types; see
/// [`Package::functions`](super::Package::functions). A query calls it on
/// values of those types, and of types that convert to them without being
/// asked: a `text` parameter takes a `postgres.varchar(20)`. A null argument
/// gives null and an error value that error, without a call.
///
/// ```
/// use nql::package::prelude::*;
/// use nql::package::function;
///
/// let text = PrimitiveType::new("text");
/// let shout = function("shout", &[("of", text.clone())], text)
///     .doc("The text in capitals.", r#"shout("hi")"#)
///     .kernel(|args| match args {
///         [Value::Text(of)] => Ok(Value::Text(of.to_uppercase().into())),
///         _ => Err("not a text".to_string()),
///     });
/// assert_eq!(shout.name, "shout");
/// ```
pub fn function(
    name: &str,
    parameters: &[(&'static str, PrimitiveType)],
    result: PrimitiveType,
) -> FunctionBuilder {
    FunctionBuilder {
        name: name.to_string(),
        parameters: parameters.to_vec(),
        result,
        doc: None,
        optional_result: false,
    }
}

/// A function being declared, finished by its `kernel`.
pub struct FunctionBuilder {
    name: String,
    parameters: Vec<(&'static str, PrimitiveType)>,
    result: PrimitiveType,
    doc: Option<Doc>,
    optional_result: bool,
}

impl FunctionBuilder {
    /// What `nq functions` shows.
    pub fn doc(mut self, summary: &'static str, example: &'static str) -> FunctionBuilder {
        self.doc = Some(Doc { summary, example });
        self
    }

    /// The result may be null although no argument is.
    pub fn optional(mut self) -> FunctionBuilder {
        self.optional_result = true;
        self
    }

    /// The function, run by `kernel` for each row: it gets one present value
    /// per parameter, and an `Err` is an error value in the result.
    pub fn kernel(self, kernel: ScalarKernel) -> ScalarFunction {
        let signature = Signature::new(&self.parameters, self.result, kernel);
        let mut function = ScalarFunction::new(&self.name, vec![signature], false);
        function.doc = self.doc;
        function.optional_result = self.optional_result;
        function
    }
}
