//! For tests: every node of a view checked against its lookups and the
//! executor.

use super::lookup::Look;
use super::tables::When;
use super::view::View;
use crate::change::{apply, Held};
use crate::exec::Executor;
use crate::types::value::Value;

impl View {
    /// After a step: each node's change applied to its value before gives its
    /// value after, ids and places too; that value is the executor's; and the
    /// inputs a node pairs have the same ids at the axes of `K`.
    #[doc(hidden)]
    pub fn check_nodes(&self) -> Result<(), String> {
        assert!(
            self.options.every_node,
            "a view that drops what it need not keep"
        );
        let executor = self
            .sources
            .iter()
            .fold(Executor::new(&self.catalog), |executor, state| {
                state.given(executor, &state.value)
            });
        let expected = executor
            .values(&self.plan, self.root)
            .map_err(|error| error.0)?;
        let look = self.look();
        for &node in &self.order {
            let kind = || format!("{node:?} {:?}", self.plan.kind(node));
            let after = look.get(node, &[], When::After);
            let value = expected[node.index()].as_ref().expect("evaluated");
            if !approximately(&after.to_value(), value) {
                return Err(format!(
                    "{}\nlooked up {:?}\nexecutor  {value:?}",
                    kind(),
                    after.to_value()
                ));
            }
            if self.steps < 2 {
                continue;
            }
            let before = look.get(node, &[], When::Before);
            let change = &self.changes[node.index()];
            if let Some(change) = change {
                let motion = &self.motions[node.index()];
                motion.allows(&before, change).map_err(|e| {
                    format!("{}\n{e}\nbefore {before:?}\nchange {change:?}", kind())
                })?;
            }
            let applied = match change {
                Some(change) => apply(&before, change).map_err(|e| {
                    format!("{}\n{e}\nbefore {before:?}\nchange {change:?}", kind())
                })?,
                None => before.clone(),
            };
            if !same(&applied, &after) {
                return Err(format!(
                    "{}\nbefore  {before:?}\nchange  {change:?}\napplied {applied:?}\nafter   {after:?}",
                    kind()
                ));
            }
            self.check_pairs(&look, node, &mut Vec::new())
                .map_err(|e| format!("{}\n{e}", kind()))?;
        }
        Ok(())
    }

    fn check_pairs(
        &self,
        look: &Look,
        node: crate::plan::node::NodeId,
        path: &mut Vec<crate::change::Step>,
    ) -> Result<(), String> {
        let rule = self.rules.get(node);
        let inputs = rule.inputs();
        if path.len() >= rule.depth() || inputs.is_empty() {
            return Ok(());
        }
        if look.combined_absence(inputs, path, When::After).is_some() {
            return Ok(());
        }
        let ids = look.ids(inputs[0], path, When::After);
        for &input in &inputs[1..] {
            let other = look.ids(input, path, When::After);
            if other != ids {
                return Err(format!("paired inputs differ: {ids:?} and {other:?}"));
            }
        }
        for (id, _) in ids {
            path.push(crate::change::Step::Id(id));
            self.check_pairs(look, node, path)?;
            path.pop();
        }
        Ok(())
    }
}

/// The same ids at the same places with values that are the same, sums aside.
fn same(a: &Held, b: &Held) -> bool {
    match (a, b) {
        (Held::Value(a), Held::Value(b)) => approximately(a, b),
        (Held::Struct(a), Held::Struct(b)) => {
            a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| same(a, b))
        }
        (Held::List(a), Held::List(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|(a, b)| a.0 == b.0 && a.1 == b.1 && same(a.2, b.2))
        }
        _ => false,
    }
}

/// Equal values: floats within a tolerance, any error for any other, the keys
/// of a dynamic object in any order.
#[doc(hidden)]
pub fn approximately(a: &Value, b: &Value) -> bool {
    let all = |a: &[Value], b: &[Value]| {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| approximately(a, b))
    };
    match (a, b) {
        (Value::Float(a), Value::Float(b)) => {
            // An infinity is close to nothing: the tolerance would be
            // infinite too.
            let finite = a.is_finite() && b.is_finite();
            let close = finite && (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0);
            a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()) || close
        }
        (Value::Error(_), Value::Error(_)) => true,
        (Value::Struct(a), Value::Struct(b)) => all(a, b),
        (Value::List(a), Value::List(b)) => all(a, b),
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, value)| b.get(key).is_some_and(|o| approximately(value, o)))
        }
        _ => a == b,
    }
}
