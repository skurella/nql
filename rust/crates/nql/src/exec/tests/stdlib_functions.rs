//! Plans that call the default catalog's functions: scalar functions and
//! operators, casts and aggregates.

use std::sync::Arc;

use super::*;
use crate::plan::functions::{ScalarSignature, choose_signature};
use crate::stdlib::aggregates::aggregates;
use crate::stdlib::function_catalog;
use crate::stdlib::types::type_catalog;
use crate::types::nql_type::ElementKind;

impl B<'_> {
    /// A call of the function `name`, the arguments already cast to its
    /// signature's types.
    fn call(&mut self, name: &str, arguments: &[NodeId]) -> NodeId {
        let catalog = function_catalog();
        let function = catalog.function(name).expect("a function");
        let op = function.as_scalar().expect("a scalar function");
        let types: Vec<NqlType> = arguments.iter().map(|&a| self.ty(a)).collect();
        let elements: Vec<ElementKind<'_>> = types.iter().map(NqlType::element_kind).collect();
        let choice =
            choose_signature(&op.signatures, &elements, &type_catalog()).expect("a signature");
        assert!(
            choice.conversions.iter().all(Option::is_none),
            "cast an argument first"
        );

        // At the arguments' axes, optional where an argument is.
        let element = NqlType {
            kind: Kind::Primitive(op.signatures[choice.index].result.clone()),
            optional: types.iter().any(|t| t.element().optional),
        };
        let output_type = element.wrap(&types[0].cardinality());
        let kind = NodeKind::Function {
            signature: ScalarSignature::new(Arc::clone(op), choice.index),
            arguments: arguments.to_vec(),
        };
        self.add(kind, output_type)
    }

    fn cast_to_float(&mut self, operand: NodeId) -> NodeId {
        let types = type_catalog();
        let int = PrimitiveType::from_name("int");
        let float = PrimitiveType::from_name("float");
        let conversion = types.conversion(&int, &float).expect("int to float");
        let operand_type = self.ty(operand);
        let mut element = float_type();
        element.optional = operand_type.element().optional;
        let output_type = element.wrap(&operand_type.cardinality());
        let kind = NodeKind::Cast {
            operand,
            conversion,
            cast_if: false,
        };
        self.add(kind, output_type)
    }

    /// `name` of the lists on the operand's first axis past `depth`.
    fn aggregate(&mut self, name: &str, operand: NodeId, depth: usize) -> NodeId {
        let operand_type = self.ty(operand);
        let aggregate = aggregates()
            .into_iter()
            .find(|a| a.name() == name)
            .expect("an aggregate");
        let signature = aggregate
            .signature_for(operand_type.strip(depth + 1), &type_catalog())
            .expect("a signature");

        // One result per row of K, optional where the folded list is.
        let mut result = signature.result.clone();
        if operand_type.is_optional_at(depth) {
            result.optional = true;
        }
        let output_type = result.wrap(&self.context(operand, depth));
        self.add(NodeKind::Aggregate { signature, operand }, output_type)
    }

    /// `value` in each row of `donor`, whose first `depth` axes it takes.
    fn broadcast(&mut self, value: Scalar, donor: NodeId, depth: usize) -> NodeId {
        let literal = self.literal(value);
        self.lift(literal, donor, 0, depth)
    }

    /// `10 / operand`, per row of the first `depth` axes of `donor`.
    fn ten_over(&mut self, operand: NodeId, donor: NodeId, depth: usize) -> NodeId {
        let ten = self.broadcast(Scalar::Int(10), donor, depth);
        self.call("/", &[ten, operand])
    }
}

#[test]
fn an_operator_error_in_a_null_row_is_not_raised() {
    // nobodies.(1 / 0), maybes.{q: 1 / zero}
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let nobodies = b.scan("nobodies");
    let one = b.broadcast(Scalar::Int(1), nobodies, 1);
    let zero = b.broadcast(Scalar::Int(0), nobodies, 1);
    let quotient = b.call("/", &[one, zero]);
    let in_nobodies = b.projection(nobodies, quotient, 1);
    let maybes = b.scan("maybes");
    let one = b.broadcast(Scalar::Int(1), maybes, 1);
    let zero = b.scan("zero");
    let zeros = b.lift(zero, maybes, 0, 1);
    let quotient = b.call("/", &[one, zeros]);
    let structure = b.structure(&[("q", quotient)], 1);
    let in_maybes = b.projection(maybes, structure, 1);

    ok(&b, in_nobodies, "[null,null]");
    err(&b, in_maybes, "division by zero");
}

#[test]
fn operators_give_null_for_null_and_an_error_value_for_a_failure() {
    // rows.(ys.(k + v)), rows.(10 / a)
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let rows = b.scan("rows");
    let ys = b.field(rows, "ys");
    let k = b.field(ys, "k");
    let v = b.field(ys, "v");
    let sum = b.call("+", &[k, v]);
    let a = b.field(rows, "a");
    let quotient = b.ten_over(a, rows, 1);
    let has = b.has_value(quotient, 1);
    let zero = b.broadcast(Scalar::Float(0.0), rows, 1);
    let coalesced = b.coalesce(quotient, zero);

    ok(&b, sum, "[[6,null,null],null,[],[4]]");
    err(&b, quotient, "division by zero");
    err(&b, has, "division by zero");
    err(&b, coalesced, "division by zero");
}

#[test]
fn and_and_or_decide_on_null_and_error_operands() {
    // rows.((a > 0) and false), rows.((a > 0) and (a < 5)), and `or` with an
    // error on one side
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let rows = b.scan("rows");
    let a = b.field(rows, "a");
    let zero = b.broadcast(Scalar::Int(0), rows, 1);
    let five = b.broadcast(Scalar::Int(5), rows, 1);
    let positive = b.call(">", &[a, zero]);
    let small = b.call("<", &[a, five]);
    let both = b.call("and", &[positive, small]);
    let no = b.broadcast(Scalar::Bool(false), rows, 1);
    let never = b.call("and", &[positive, no]);
    let failing = b.ten_over(zero, rows, 1);
    let float_zero = b.cast_to_float(zero);
    let failed = b.call(">", &[failing, float_zero]);
    let either = b.call("or", &[positive, failed]);
    let yes = b.broadcast(Scalar::Bool(true), rows, 1);
    let always = b.call("or", &[failed, yes]);

    ok(&b, both, "[true,null,false,false]");
    ok(&b, never, "[false,false,false,false]");
    err(&b, either, "division by zero");
    ok(&b, always, "[true,true,true,true]");
}

#[test]
fn aggregates_fold_each_rows_list_and_give_null_for_a_null_one() {
    // rows.(sum(xs)), rows.(count(xs)), rows.(count(zz)), rows.(min(xs)),
    // rows.(avg(xs)), rows.(single(xs))
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let rows = b.scan("rows");
    let xs = b.field(rows, "xs");
    let zz = b.field(rows, "zz");
    let sum = b.aggregate("sum", xs, 1);
    let count = b.aggregate("count", xs, 1);
    let lists = b.aggregate("count", zz, 1);
    let min = b.aggregate("min", xs, 1);
    let floats = b.cast_to_float(xs);
    let avg = b.aggregate("avg", floats, 1);
    let single = b.aggregate("single", xs, 1);

    ok(&b, sum, "[6,null,0,4]");
    ok(&b, count, "[3,null,0,1]");
    ok(&b, lists, "[3,null,0,2]");
    ok(&b, min, "[1,null,null,4]");
    ok(&b, avg, "[2.0,null,null,4.0]");
    err(
        &b,
        single,
        "single needs exactly one element, got 3 elements",
    );
}

#[test]
fn an_error_element_fails_an_aggregate_that_does_not_take_it() {
    // count(xs.(10 / it)), sum(...), any(xs.(10 / it > 1)), all(...), and
    // rows.(sum(10 / xs)), where no list has an error
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let xs = b.scan("xs");
    let quotient = b.ten_over(xs, xs, 1);
    let count = b.aggregate("count", quotient, 0);
    let sum = b.aggregate("sum", quotient, 0);
    let one = b.broadcast(Scalar::Int(1), xs, 1);
    let one = b.cast_to_float(one);
    let big = b.call(">", &[quotient, one]);
    let any = b.aggregate("any", big, 0);
    let all = b.aggregate("all", big, 0);
    let rows = b.scan("rows");
    let row_xs = b.field(rows, "xs");
    let ten = b.broadcast(Scalar::Int(10), rows, 1);
    let ten = b.lift(ten, row_xs, 1, 2);
    let quotient = b.call("/", &[ten, row_xs]);
    let row_sums = b.aggregate("sum", quotient, 1);

    ok(&b, count, "3");
    err(&b, sum, "division by zero");
    ok(&b, any, "true");
    err(&b, all, "division by zero");
    ok(&b, row_sums, "[18.333333333333332,null,0.0,2.5]");
}

#[test]
fn a_filter_predicate_that_is_an_error_makes_the_list_that_error() {
    // xs[10 / it > 3], rows.(xs[10 / it > 3])
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let xs = b.scan("xs");
    let quotient = b.ten_over(xs, xs, 1);
    let three = b.broadcast(Scalar::Int(3), xs, 1);
    let three = b.cast_to_float(three);
    let keep = b.call(">", &[quotient, three]);
    let filtered = b.filter(xs, keep);
    let rows = b.scan("rows");
    let row_xs = b.field(rows, "xs");
    let quotient = b.ten_over(row_xs, row_xs, 2);
    let three = b.broadcast(Scalar::Int(3), row_xs, 2);
    let three = b.cast_to_float(three);
    let keep = b.call(">", &[quotient, three]);
    let per_row = b.filter(row_xs, keep);

    err(&b, filtered, "division by zero");
    ok(&b, per_row, "[[1,2,3],null,[],[]]");
}

#[test]
fn the_type_functions_apply_to_each_type() {
    // [int, int?, list(int), list(int?)?], types.(list(t)), types.(t?)
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let int = b.literal(Scalar::Type(int_type_value(false)));
    let optional_int = b.call("?", &[int]);
    let ints = b.call("list", &[int]);
    let optional_ints = b.call("list", &[optional_int]);
    let nullable = b.call("?", &[optional_ints]);
    let all = b.list_literal(&[int, optional_int, ints, nullable], 0);
    let types = b.scan("types");
    let t = b.field(types, "t");
    let lists_of = b.call("list", &[t]);
    let optional_of = b.call("?", &[t]);

    ok(&b, all, "[\"int\",\"int?\",\"list(int)\",\"list(int?)?\"]");
    ok(
        &b,
        lists_of,
        "[\"list(int)\",\"list(int?)\",\"list(list(int))\",\"list(int)\",\"list(list(int?))\"]",
    );
    err(&b, optional_of, "type 'int?' is already optional");
}
