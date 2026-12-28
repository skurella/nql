//! The `result:` / `execution error:` section.

use nql::exec::Executor;
use nql::plan::catalog::{SchemaCatalog, TypeCatalog};
use nql::plan::node::{NodeId, Plan};

use super::plan::{Planned, catalogs};
use super::{Describing, Step};
use crate::description::{Header, Section};

pub(super) fn run(describing: &mut Describing) -> Step {
    let planned = describing.planned.as_ref();
    let Planned { built, schema } = planned.expect("the plan stage ran first");
    run_plan(&built.plan, built.root, schema, &catalogs().types)
}

/// What running the plan below `root` on `catalog` gives, as Python's
/// `describe` does: every node's value is checked against its type, with the
/// primitives held as `types` says.
fn run_plan(plan: &Plan, root: NodeId, catalog: &SchemaCatalog, types: &dyn TypeCatalog) -> Step {
    let section = match Executor::checked(catalog, types).describe(plan, root) {
        Ok(json) => Section {
            header: Header::Result,
            text: json,
        },
        Err(error) => Section {
            header: Header::ExecutionError,
            text: error.0.trim_end_matches('\n').to_string(),
        },
    };
    Step::End(vec![section])
}

#[cfg(test)]
mod tests {
    use nql::plan::node::NodeKind;
    use nql::stdlib::types::type_catalog;
    use nql::types::nql_type::{Kind, NqlType, PrimitiveType};
    use nql::types::value::{Scalar, Value};

    use super::*;

    fn int_type(optional: bool) -> NqlType {
        NqlType {
            kind: Kind::Primitive(PrimitiveType::from_name("int")),
            optional,
        }
    }

    fn only_section(plan: &Plan, root: NodeId, catalog: &SchemaCatalog) -> Section {
        let Step::End(mut sections) = run_plan(plan, root, catalog, &type_catalog()) else {
            panic!("a result ends a description");
        };
        assert_eq!(sections.len(), 1);
        sections.remove(0)
    }

    #[test]
    fn a_plan_that_runs_has_its_result_and_one_that_fails_its_error() {
        let mut catalog = SchemaCatalog::new();
        catalog.register("five", int_type(true), Value::Null);
        let mut plan = Plan::new();
        let kind = NodeKind::Literal {
            value: Scalar::Int(7),
        };
        let seven = plan.add(kind, int_type(false));
        let five = plan.add(NodeKind::Scan { key: "five".into() }, int_type(true));
        let kind = NodeKind::AssertPresent {
            operand: five,
            depth: 0,
        };
        let present = plan.add(kind, int_type(false));

        let result = only_section(&plan, seven, &catalog);
        let error = only_section(&plan, present, &catalog);

        assert_eq!(result.header, Header::Result);
        assert_eq!(result.text, "7");
        assert_eq!(error.header, Header::ExecutionError);
        assert_eq!(error.text, "'!' found null");
    }
}
