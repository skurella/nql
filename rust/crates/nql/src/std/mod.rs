//! The standard type catalog, scalar functions, list functions and JSON
//! catalogs.

pub mod accumulator;
pub mod aggregates;
pub mod conforms;
pub mod corpus;
pub mod derived;
pub mod list_functions;
pub mod numbers;
pub mod operators;
pub mod recurse;
pub mod sessions;
mod sort;
pub mod text;
pub mod time_functions;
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
    let scalar = text::scalar_functions()
        .into_iter()
        .chain(numbers::scalar_functions())
        .chain(time_functions::scalar_functions());
    for function in scalar {
        catalog.insert(function);
    }
    catalog.insert(Arc::new(time_functions::WindowsFunction::new()));
    catalog.insert(Arc::new(text::SplitFunction::new()));
    catalog.insert(Arc::new(text::JoinFunction::new()));
    catalog.insert(Arc::new(sort::SortFunction::new()));
    for descending in [false, true] {
        catalog.insert(Arc::new(sort::DirectionFunction::new(descending)));
    }
    catalog.insert(Arc::new(sort::DistinctFunction::new()));
    catalog.insert(Arc::new(sessions::SessionsFunction::new()));
    for all in [false, true] {
        catalog.insert(Arc::new(sort::UnionFunction::new(all)));
    }
    catalog.insert(Arc::new(recurse::RecurseFunction::new()));
    catalog
}
