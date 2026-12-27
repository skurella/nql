//! One value of JSON text at hand, such as a message.

use nql::types::ty::NqlType;
use nql::types::value::Value;

use crate::input::{whole_text, Next};
use crate::parse::{Fit, Keys};

/// Reads values of JSON; object keys are shared between them.
#[derive(Default)]
pub struct Decoder {
    keys: Keys,
}

impl Decoder {
    /// The value of `ty` that `bytes`, one JSON value, holds: what does not fit
    /// the type is an error value in its place. An error: not JSON, as `name`
    /// says where.
    pub fn decode(&mut self, bytes: &[u8], ty: &NqlType, name: &str) -> Result<Value, String> {
        let fit = Fit { strict: false };
        let found = whole_text(name, (1, 0), bytes, &mut self.keys, |parser| {
            parser.typed(ty, fit)
        });
        match found {
            Ok(Next::Row(value)) => Ok(value),
            Ok(_) => Err(format!("{name}: no value")),
            Err(error) => Err(error.0.into()),
        }
    }
}
