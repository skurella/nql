//! The standard type catalog, scalar functions, list functions and JSON
//! catalogs.

pub mod aggregates;
pub mod conforms;
pub mod corpus;
pub mod list_functions;
pub mod operators;
pub mod types;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use crate::plan::functions::{AggregateFunction, FunctionCatalog};

/// The standard function catalog: every scalar function, the aggregates, each
/// wrapped in `AggregateFunction`, `group`, `flatten` and `has_value`.
pub fn function_catalog() -> FunctionCatalog {
    let mut catalog = FunctionCatalog::new();
    for function in operators::scalar_functions() {
        catalog.insert(function);
    }
    for aggregate in aggregates::aggregates() {
        catalog.insert(Arc::new(AggregateFunction::new(aggregate)));
    }
    catalog.insert(Arc::new(list_functions::GroupFunction::new()));
    catalog.insert(Arc::new(list_functions::FlattenFunction::new()));
    catalog.insert(Arc::new(list_functions::HasValueFunction::new()));
    for function in crate::plan::dynamic::DynamicFunction::all() {
        catalog.insert(function);
    }
    catalog
}
