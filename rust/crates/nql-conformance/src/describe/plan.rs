//! The `type:` and `plan:` sections, or `annotation error:` / `unsupported:`.

mod checks;

use std::sync::OnceLock;

use nql::error::ErrorKind;
use nql::plan::builder::{Builder, Built};
use nql::plan::catalog::SchemaCatalog;
use nql::plan::format::format_lqp;
use nql::plan::functions::FunctionCatalog;
use nql::stdlib::corpus::load_catalogs;
use nql::stdlib::function_catalog;
use nql::stdlib::types::{DefaultTypeCatalog, type_catalog};
use nql::syntax::error_format::format_error;
use nql::types::type_text::TypeFormatter;

use super::{Describing, Step, section};
use crate::description::{Header, Section};
use crate::{read_file, repository_root};

/// What every query is built with.
pub(super) struct Catalogs {
    schemas: Vec<(String, SchemaCatalog)>,
    functions: FunctionCatalog,
    pub(super) types: DefaultTypeCatalog,
}

/// A built query and the schema catalog it was built on.
pub(super) struct Planned {
    pub(super) built: Built,
    pub(super) schema: &'static SchemaCatalog,
}

/// The corpus' schema catalogs and the default function and type catalogs,
/// made once.
pub(super) fn catalogs() -> &'static Catalogs {
    static CATALOGS: OnceLock<Catalogs> = OnceLock::new();
    CATALOGS.get_or_init(|| {
        let corpus = read_file(&repository_root().join("rust/corpus/corpus.json"));
        Catalogs {
            schemas: load_catalogs(&corpus),
            functions: function_catalog(),
            types: type_catalog(),
        }
    })
}

pub(super) fn run(describing: &mut Describing) -> Step {
    let ast = describing.ast.as_ref().expect("the ast stage ran first");
    let catalogs = catalogs();
    let mut schemas = catalogs.schemas.iter();
    let (_, schema) = schemas
        .find(|(name, _)| name == describing.catalog)
        .unwrap_or_else(|| panic!("no catalog '{}'", describing.catalog));
    let builder = Builder::new(schema, &catalogs.functions, &catalogs.types);
    let built = match builder.build(ast) {
        Ok(built) => built,
        Err(error) => {
            let header = match error.kind {
                ErrorKind::Annotation => Header::AnnotationError,
                ErrorKind::Unsupported => Header::Unsupported,
                ErrorKind::Parse => panic!("the builder gave a parse error: {error}"),
            };
            let text = format_error(&error, describing.source);
            return Step::End(vec![section(header, &text)]);
        }
    };

    // The checks every built plan passes; a failure panics, so the query
    // differs.
    checks::check_plan(describing.source, &built);

    // The type with the plan's alignment names, then the plan.
    let mut type_formatter = TypeFormatter::default();
    let plan_text = format_lqp(&built.plan, built.root, &mut type_formatter);
    let type_text = type_formatter.format(built.plan.output_type(built.root));
    let sections = vec![
        Section {
            header: Header::Type,
            text: type_text,
        },
        section(Header::Plan, &plan_text),
    ];
    describing.planned = Some(Planned { built, schema });
    Step::Continue(sections)
}
