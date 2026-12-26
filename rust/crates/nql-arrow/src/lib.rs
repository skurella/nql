//! Arrow and Parquet for NQL: Arrow types as NQL primitives, record batches to
//! rows and back, and the `parquet` and `arrow` (IPC) packages.

mod decode;
mod encode;
mod files;
mod ipc;
mod parquet_file;
mod types;

pub use decode::batch_to_rows;
pub use encode::{rows_to_batch, schema_of};
pub use ipc::Arrow;
pub use parquet_file::Parquet;
pub use types::type_of;

/// The `arrow` package: the Arrow types, and Arrow IPC (Feather 2) files.
pub fn package() -> Arrow {
    Arrow
}

/// The `parquet` package.
pub fn parquet() -> Parquet {
    Parquet
}
