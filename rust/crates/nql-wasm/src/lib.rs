//! The playground bridge: a `Session` over one catalog whose `run` and
//! `run_facts` (together `run_nql`'s result), `check` and `check_spans`
//! (together `nql_check`'s) and `schema` return what the Python bridge's
//! `run_nql`, `nql_check` and `describe_schema` return (`bridge.rs` makes
//! the data, this file hands it to JS).
//!
//! A panic is a trap (`panic = "abort"`), so a Rust bug stops the query, not
//! the page: the JS wrapper (`web/lib/nqlWasmRuntime.ts`) rebuilds the
//! module and the session before the next call. What a query needs is one
//! call (`run`, `check`) and each optional fact another (`run_facts`,
//! `check_spans`, `schema`), so a panic in a fact costs that fact, not the
//! query's result or error.

mod bridge;

use js_sys::{Array, BigInt, Object};
use wasm_bindgen::prelude::*;

use bridge::{Bridge, Data};

/// Ints up to this magnitude are JS Numbers; beyond it they are BigInts.
const MAX_SAFE_INT: u64 = (1 << 53) - 1;

/// `data` as a JS value. An object is made as `Object.fromEntries` makes
/// it, so a field named `__proto__` stays a field.
fn to_js(data: &Data) -> JsValue {
    match data {
        Data::Null => JsValue::NULL,
        Data::Bool(b) => JsValue::from_bool(*b),
        Data::Int(n) if n.unsigned_abs() <= MAX_SAFE_INT => JsValue::from_f64(*n as f64),
        Data::Int(n) => BigInt::from(*n).into(),
        Data::Float(x) => JsValue::from_f64(*x),
        Data::Text(text) => JsValue::from_str(text),
        Data::List(items) => {
            let array = Array::new_with_length(items.len() as u32);
            for (index, item) in items.iter().enumerate() {
                array.set(index as u32, to_js(item));
            }
            array.into()
        }
        Data::Object(entries) => {
            let pairs = Array::new_with_length(entries.len() as u32);
            for (index, (key, value)) in entries.iter().enumerate() {
                let pair = Array::of2(&JsValue::from_str(key), &to_js(value));
                pairs.set(index as u32, pair.into());
            }
            Object::from_entries(&pairs)
                .expect("entries are pairs")
                .into()
        }
    }
}

/// The catalog a query runs on, and what it needs to run one.
#[wasm_bindgen]
pub struct Session {
    bridge: Bridge,
}

#[wasm_bindgen]
impl Session {
    /// A session over the catalog written as `corpus.json` writes one: an
    /// array of `{name, type, value}`.
    #[wasm_bindgen(constructor)]
    pub fn new(catalog_json: &str) -> Session {
        Session {
            bridge: Bridge::new(catalog_json),
        }
    }

    /// `run_nql` without the optional facts: `{ok, result, plan}` or
    /// `{ok: false, error}`.
    pub fn run(&self, query: &str) -> JsValue {
        to_js(&self.bridge.run_core(query))
    }

    /// The optional facts of a run, `{plan_graph, result_type}`; `null` if
    /// the query does not build.
    pub fn run_facts(&self, query: &str) -> JsValue {
        to_js(&self.bridge.run_facts(query))
    }

    /// `nql_check` without the hover types: `{error, spans: null}`.
    pub fn check(&self, query: &str) -> JsValue {
        to_js(&self.bridge.check_error(query))
    }

    /// The hover types of a query without an error, else `null`.
    pub fn check_spans(&self, query: &str) -> JsValue {
        to_js(&self.bridge.check_spans(query))
    }

    /// `describe_schema`: the catalog's type trees.
    pub fn schema(&self) -> JsValue {
        to_js(&self.bridge.schema())
    }
}

/// Python's `repr` literals in a text plan, as NQL literals: the rule the
/// playground snapshot test applies to the plan of a committed (Python)
/// snapshot before comparing it with this build's.
#[wasm_bindgen]
pub fn rust_literals_of_python_plan(plan: &str) -> String {
    nql::syntax::pyrepr::rewrite_lines(
        &nql::syntax::pyrepr::rewrite_lines(plan, "literal "),
        "scan ",
    )
}

/// Panics, for the test that a trap is recovered from. Not part of the
/// bridge.
#[wasm_bindgen]
pub fn panic_for_test() {
    panic!("panic_for_test");
}

/// Reports a panic's message on the console before the trap.
#[wasm_bindgen(start)]
fn start() {
    std::panic::set_hook(Box::new(|info| {
        web_console_error(&info.to_string());
    }));
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = error)]
    fn web_console_error(message: &str);
}
