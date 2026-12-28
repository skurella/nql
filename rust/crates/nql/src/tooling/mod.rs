//! Facts about a query and schema for the playground and other tools: the
//! plan graph, type spans and schema display (Python's `nql/tooling/`). Not
//! part of the pipeline, which never imports it. The JSON values keep the
//! insertion order of Python's dicts (`serde_json` with `preserve_order`),
//! and omit a key where Python does.

pub mod plan_graph;
pub mod schema_display;
pub mod type_spans;

pub use plan_graph::plan_graph;
pub use schema_display::{describe_schema, describe_type};
pub use type_spans::typed_spans;

#[cfg(all(test, feature = "stdlib"))]
mod tests;
