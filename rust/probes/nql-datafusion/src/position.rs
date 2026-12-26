//! A table with each row's place, (file, row), which DataFusion does not give:
//! the tie-break that makes an order NQL's stable one, and a limit without an
//! order the first rows.

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use datafusion::arrow::datatypes::{DataType, Field, SchemaRef};
use datafusion::catalog::{Session, TableProvider};
use datafusion::datasource::listing::PartitionedFile;
use datafusion::datasource::physical_plan::{FileScanConfigBuilder, ParquetSource};
use datafusion::datasource::source::DataSourceExec;
use datafusion::datasource::table_schema::TableSchema;
use datafusion::error::Result;
use datafusion::execution::object_store::ObjectStoreUrl;
use datafusion::logical_expr::{Expr, TableType};
use datafusion::parquet::arrow::RowNumber;
use datafusion::physical_plan::ExecutionPlan;
use datafusion::scalar::ScalarValue;

pub const FILE: &str = "__file";
pub const ROW: &str = "__row";

#[derive(Debug)]
pub struct Positioned {
    files: Vec<PathBuf>,
    schema: TableSchema,
}

impl Positioned {
    pub fn new(files: Vec<PathBuf>, file_schema: SchemaRef) -> Positioned {
        let file = Field::new(FILE, DataType::Int32, false);
        let row = Field::new(ROW, DataType::Int64, false).with_extension_type(RowNumber);
        let schema = TableSchema::builder(file_schema)
            .with_table_partition_cols(vec![Arc::new(file)])
            .with_virtual_columns(vec![Arc::new(row)])
            .build();
        Positioned { files, schema }
    }
}

#[async_trait]
impl TableProvider for Positioned {
    fn schema(&self) -> SchemaRef {
        self.schema.table_schema().clone()
    }

    fn table_type(&self) -> TableType {
        TableType::Base
    }

    async fn scan(
        &self,
        _state: &dyn Session,
        projection: Option<&[usize]>,
        _filters: &[Expr],
        _limit: Option<usize>,
    ) -> Result<Arc<dyn ExecutionPlan>> {
        let mut files = Vec::new();
        for (i, path) in self.files.iter().enumerate() {
            let size = std::fs::metadata(path)?.len();
            let mut file = PartitionedFile::new(path.to_string_lossy().into_owned(), size);
            file.object_meta.location =
                datafusion::object_store::path::Path::from_absolute_path(path)?;
            file.partition_values = vec![ScalarValue::Int32(Some(i as i32))];
            files.push(file);
        }
        let source = Arc::new(ParquetSource::new(self.schema.clone()));
        let config = FileScanConfigBuilder::new(ObjectStoreUrl::local_filesystem(), source)
            .with_file_group(files.into())
            .with_projection_indices(projection.map(<[usize]>::to_vec))?
            .build();
        Ok(DataSourceExec::from_data_source(config))
    }
}
