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
pub use types::type_of;

/// The `arrow` package: the Arrow types, and Arrow IPC (Feather 2) files.
pub fn package() -> ipc::Arrow {
    ipc::Arrow
}

/// The `parquet` package.
pub fn parquet() -> parquet_file::Parquet {
    parquet_file::Parquet
}
