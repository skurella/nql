//! The standard type catalog, operators, aggregates and JSON catalogs.
//! `group`/`flatten`/`has_value` are added by C4.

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

/// The standard function catalog: every operator, and each aggregate
/// wrapped in `AggregateFunction`.
pub fn function_catalog() -> FunctionCatalog {
    let mut catalog = FunctionCatalog::new();
    catalog.binary = operators::binary_operators();
    catalog.unary = operators::unary_operators();
    for aggregate in aggregates::aggregates() {
        catalog.functions.insert(
            aggregate.name().to_string(),
            Arc::new(AggregateFunction(aggregate)),
        );
    }
    catalog
        .functions
        .insert("group".to_string(), Arc::new(list_functions::GroupFunction));
    catalog.functions.insert(
        "flatten".to_string(),
        Arc::new(list_functions::FlattenFunction),
    );
    catalog.functions.insert(
        "has_value".to_string(),
        Arc::new(list_functions::HasValueFunction),
    );
    catalog
}
