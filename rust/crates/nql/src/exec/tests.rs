//! Tests of the executor on hand-built plans. Each plan is the one Python
//! prints for the query in its comment (on the `t` catalog below, built the
//! same way in Python); the expected result is Python's, as compact JSON.

use std::sync::Arc;

use super::*;
use crate::plan::catalog::{SchemaCatalog, TypeCatalog};
use crate::plan::functions::{choose_signature, FunctionCatalog, OpSignature};
use crate::plan::node::Plan;
use crate::stdlib::aggregates::aggregates;
use crate::stdlib::function_catalog;
use crate::stdlib::types::{type_catalog, DefaultTypeCatalog};
use crate::types::cardinality::{prefix, suffix, Alignment, Axis, Minted};
use crate::types::element::{Element, FieldDef, PrimitiveType, StructType};
use crate::types::ty::{common_type, effective_field_type, present_at, relative_field_type};

// --- Values and types ------------------------------------------------------------

fn int(n: i64) -> Value {
    Value::Int(n)
}

fn text(s: &str) -> Value {
    Value::Text(Arc::from(s))
}

fn list(items: Vec<Value>) -> Value {
    Value::List(items)
}

fn ints(items: &[i64]) -> Value {
    list(items.iter().map(|n| int(*n)).collect())
}

fn strukt(fields: Vec<Value>) -> Value {
    Value::Struct(fields)
}

fn error(message: &str) -> Value {
    Value::Error(Arc::from(message))
}

fn elem(name: &str) -> Element {
    Element::primitive(name)
}

/// A type with one fresh catalog axis per `true`/`false` in `axes` (the flag
/// says whether that list may be null).
fn ty(element: Element, axes: &[bool], optional: bool) -> NqlType {
    let cardinality = axes
        .iter()
        .map(|a| Axis::new(Alignment::catalog("t"), *a))
        .collect();
    NqlType::new(element, cardinality, optional)
}

fn prim_ty(name: &str, axes: &[bool], optional: bool) -> NqlType {
    ty(elem(name), axes, optional)
}

fn struct_elem(fields: Vec<(&str, NqlType)>) -> Element {
    Element::Struct(StructType::new(
        fields
            .into_iter()
            .map(|(name, ty)| FieldDef::new(name, ty))
            .collect(),
    ))
}

/// The `t` catalog; the expected results were computed with Python on a
/// catalog of the same types and values.
fn t_catalog() -> SchemaCatalog {
    let mut c = SchemaCatalog::new();
    let lecture = struct_elem(vec![
        ("week", prim_ty("int", &[], false)),
        ("n", prim_ty("int", &[], true)),
    ]);
    let course = struct_elem(vec![
        ("title", prim_ty("text", &[], false)),
        ("lectures", ty(lecture, &[false], false)),
        ("marks", prim_ty("int", &[false], false)),
    ]);
    let lec = |week: i64, n: Option<i64>| strukt(vec![int(week), n.map_or(Value::Null, int)]);
    c.register("ones", prim_ty("int", &[], false), int(1));
    c.register("zero", prim_ty("int", &[], false), int(0));
    c.register("xs", prim_ty("int", &[false], false), ints(&[3, 0, 2]));
    c.register("empty", prim_ty("int", &[false], false), ints(&[]));
    c.register(
        "fs",
        prim_ty("float", &[false], false),
        list(vec![
            Value::Float(0.0),
            Value::Float(-0.0),
            Value::Float(1.5),
            Value::Float(0.0),
        ]),
    );
    c.register(
        "names",
        prim_ty("text", &[false], false),
        list(vec![
            text("b"),
            text("a"),
            text("b"),
            text("é☃😀\"\\\n\u{7f}/"),
        ]),
    );
    c.register(
        "grid",
        prim_ty("int", &[false, false], false),
        list(vec![ints(&[1]), ints(&[]), ints(&[2, 3])]),
    );
    c.register(
        "cube",
        prim_ty("int", &[false, false, false], false),
        list(vec![
            list(vec![ints(&[1]), ints(&[])]),
            list(vec![]),
            list(vec![list(vec![int(2), int(3)])]),
        ]),
    );
    c.register(
        "courses",
        ty(course, &[false], false),
        list(vec![
            strukt(vec![
                text("A"),
                list(vec![lec(1, Some(5)), lec(2, None), lec(3, Some(7))]),
                ints(&[1, 2]),
            ]),
            strukt(vec![text("B"), list(vec![]), ints(&[])]),
            strukt(vec![text("C"), list(vec![lec(4, None)]), ints(&[3, 0, 9])]),
        ]),
    );
    let person = struct_elem(vec![
        ("name", prim_ty("text", &[], false)),
        ("age", prim_ty("int", &[], true)),
    ]);
    c.register(
        "people",
        ty(person, &[false], false),
        list(vec![
            strukt(vec![text("a"), int(30)]),
            strukt(vec![text("b"), Value::Null]),
            strukt(vec![text("a"), Value::Null]),
        ]),
    );
    c
}

// --- Plan builder ------------------------------------------------------------------

/// Builds a plan node by node, working out each node's type as the builder
/// does; `Plan::add` checks the result.
struct B<'a> {
    plan: Plan,
    catalog: &'a SchemaCatalog,
    functions: FunctionCatalog,
    types: DefaultTypeCatalog,
}

impl<'a> B<'a> {
    fn new(catalog: &'a SchemaCatalog) -> B<'a> {
        B {
            plan: Plan::new(),
            catalog,
            functions: function_catalog(),
            types: type_catalog(),
        }
    }

    fn ty(&self, id: NodeId) -> &NqlType {
        self.plan.ty(id)
    }

    fn card_len(&self, id: NodeId) -> usize {
        self.ty(id).cardinality.len()
    }

    fn add(&mut self, kind: NodeKind, ty: NqlType) -> NodeId {
        self.plan.add(kind, ty)
    }

    fn scan(&mut self, key: &str) -> NodeId {
        let ty = self.catalog.get_type(key).expect("catalog entry").clone();
        self.add(NodeKind::Scan { key: key.into() }, ty)
    }

    fn lit(&mut self, value: Value) -> NodeId {
        let name = match &value {
            Value::Int(_) => "int",
            Value::Float(_) => "float",
            Value::Text(_) => "text",
            Value::Bool(_) => "bool",
            other => panic!("not a literal {other:?}"),
        };
        self.add(NodeKind::Literal { value }, prim_ty(name, &[], false))
    }

    fn lift(&mut self, producer: NodeId, donor: NodeId, zip_depth: usize) -> NodeId {
        let p = self.ty(producer).clone();
        let mut cardinality = self.ty(donor).cardinality.clone();
        cardinality.extend_from_slice(suffix(&p.cardinality, zip_depth));
        self.add(
            NodeKind::Lift {
                producer,
                donor,
                zip_depth,
            },
            NqlType::new(p.element, cardinality, p.optional),
        )
    }

    fn field(&mut self, producer: NodeId, name: &str) -> NodeId {
        let producer_type = self.ty(producer).clone();
        let field_type = producer_type.struct_element().get_field(name).ty.clone();
        let out = effective_field_type(&field_type, &producer_type);
        self.add(
            NodeKind::FieldAccess {
                producer,
                field_name: name.into(),
            },
            out,
        )
    }

    fn binary(&mut self, symbol: &str, left: NodeId, right: NodeId) -> NodeId {
        let op = self.functions.binary_operator(symbol);
        let elements = [
            self.ty(left).element.clone(),
            self.ty(right).element.clone(),
        ];
        let choice = choose_signature(&op.signatures, &elements, &self.types).expect("a signature");
        let result = op.signatures[choice.index].result.clone();
        let l = self.ty(left).clone();
        let optional = l.optional || self.ty(right).optional;
        self.add(
            NodeKind::BinaryExpr {
                signature: OpSignature::new(op, choice.index),
                left,
                right,
            },
            NqlType::new(Element::Primitive(result), l.cardinality, optional),
        )
    }

    fn unary(&mut self, symbol: &str, operand: NodeId) -> NodeId {
        let op = self.functions.unary_operator(symbol);
        let o = self.ty(operand).clone();
        let choice = choose_signature(
            &op.signatures,
            std::slice::from_ref(&o.element),
            &self.types,
        )
        .expect("a signature");
        let result = op.signatures[choice.index].result.clone();
        self.add(
            NodeKind::UnaryExpr {
                signature: OpSignature::new(op, choice.index),
                operand,
            },
            NqlType::new(Element::Primitive(result), o.cardinality, o.optional),
        )
    }

    fn cast_to_float(&mut self, operand: NodeId) -> NodeId {
        let conversion = self
            .types
            .conversion(&PrimitiveType::new("int"), &PrimitiveType::new("float"))
            .expect("int to float");
        let o = self.ty(operand).clone();
        self.add(
            NodeKind::Cast {
                operand,
                conversion,
                cast_if: false,
            },
            NqlType::new(elem("float"), o.cardinality, o.optional),
        )
    }

    fn aggregate(&mut self, name: &str, operand: NodeId) -> NodeId {
        let o = self.ty(operand).clone();
        let depth = o.cardinality.len() - 1;
        let element = relative_field_type(&o, &o.cardinality);
        let aggregate = aggregates()
            .into_iter()
            .find(|a| a.name() == name)
            .expect("an aggregate");
        let signature = aggregate
            .signature_for(&element, &self.types)
            .expect("a signature");
        let mut cardinality = prefix(&o.cardinality, depth).to_vec();
        cardinality.extend(signature.result.cardinality.iter().cloned());
        let out = NqlType::new(
            signature.result.element.clone(),
            cardinality,
            signature.result.optional,
        );
        self.add(NodeKind::Aggregate { signature, operand }, out)
    }

    fn filter(&mut self, input: NodeId, predicate: NodeId) -> NodeId {
        let mut out = self.ty(input).clone();
        let rows = self.card_len(predicate);
        out.cardinality[rows - 1] = Axis::new(
            Alignment::minted(Minted::Rows),
            out.cardinality[rows - 1].optional,
        );
        self.add(NodeKind::Filter { input, predicate }, out)
    }

    fn flatten(&mut self, input: NodeId, context_depth: usize) -> NodeId {
        let i = self.ty(input).clone();
        let mut cardinality = prefix(&i.cardinality, context_depth).to_vec();
        cardinality.push(Axis::new(Alignment::minted(Minted::Rows), false));
        self.add(
            NodeKind::Flatten { input },
            NqlType::new(i.element, cardinality, i.optional),
        )
    }

    /// A projection; `input` None for a struct at no cardinality.
    fn project(&mut self, fields: Vec<(&str, NodeId)>, input: Option<NodeId>) -> NodeId {
        let cardinality = input.map_or(vec![], |i| self.ty(i).cardinality.clone());
        let struct_fields = fields
            .iter()
            .map(|(name, node)| {
                FieldDef::new(name, relative_field_type(self.ty(*node), &cardinality))
            })
            .collect();
        let out = NqlType::new(
            Element::Struct(StructType::new(struct_fields)),
            cardinality,
            false,
        );
        self.add(
            NodeKind::Projection {
                fields: fields
                    .into_iter()
                    .map(|(name, node)| (name.to_string(), node))
                    .collect(),
                input,
            },
            out,
        )
    }

    fn list_literal(&mut self, elements: Vec<NodeId>, depth: usize) -> NodeId {
        let context = prefix(&self.ty(elements[0]).cardinality, depth).to_vec();
        let relative: Vec<NqlType> = elements
            .iter()
            .map(|e| relative_field_type(self.ty(*e), &context))
            .collect();
        let common = common_type(&relative, Minted::Literal).expect("a common type");
        let mut cardinality = context;
        cardinality.push(Axis::new(Alignment::minted(Minted::Literal), false));
        cardinality.extend(common.cardinality.iter().cloned());
        self.add(
            NodeKind::ListLiteral { elements, depth },
            NqlType::new(common.element, cardinality, common.optional),
        )
    }

    /// `group input by key`; `key` is a projection over `input`; `kept` are
    /// the input fields that stay in the value rows.
    fn group(&mut self, input: NodeId, key: NodeId, kept: &[&str]) -> NodeId {
        let i = self.ty(input).clone();
        let k = self.ty(key).clone();
        let value_fields = i
            .struct_element()
            .fields
            .iter()
            .filter(|f| kept.contains(&f.name.as_str()))
            .cloned()
            .collect();
        let value_type = NqlType::new(
            Element::Struct(StructType::new(value_fields)),
            vec![Axis::new(Alignment::minted(Minted::Value), false)],
            false,
        );
        let mut cardinality = prefix(&i.cardinality, i.cardinality.len() - 1).to_vec();
        cardinality.push(Axis::new(Alignment::minted(Minted::Groups), false));
        let out = NqlType::new(
            struct_elem(vec![
                ("key", NqlType::new(k.element, vec![], false)),
                ("value", value_type),
            ]),
            cardinality,
            false,
        );
        self.add(NodeKind::GroupBy { input, key }, out)
    }

    fn coalesce(&mut self, value: NodeId, fallback: NodeId) -> NodeId {
        let v = self.ty(value).clone();
        let f = self.ty(fallback).clone();
        self.add(
            NodeKind::Coalesce { value, fallback },
            NqlType::new(v.element, v.cardinality, f.optional),
        )
    }

    fn has_value(&mut self, operand: NodeId, context_depth: usize) -> NodeId {
        let cardinality = prefix(&self.ty(operand).cardinality, context_depth).to_vec();
        self.add(
            NodeKind::HasValue { operand },
            NqlType::new(Element::bool(), cardinality, false),
        )
    }

    fn assert_present(&mut self, operand: NodeId, depth: usize) -> NodeId {
        let out = present_at(self.ty(operand), depth);
        self.add(NodeKind::AssertPresent { operand, depth }, out)
    }

    /// The result as compact JSON, or the error message; with the checked
    /// executor, so every node's value is checked against its type.
    fn run(&self, root: NodeId) -> Result<String, String> {
        let executor = Executor::new(self.catalog).checked();
        match executor.execute(&self.plan, root) {
            Ok(value) => Ok(compact(&format_result_json(&value, self.ty(root)))),
            Err(e) => Err(e.0),
        }
    }
}

/// `json` without the whitespace outside strings.
fn compact(json: &str) -> String {
    let mut out = String::new();
    let mut in_string = false;
    let mut escaped = false;
    for c in json.chars() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
            out.push(c);
        } else if !c.is_whitespace() {
            out.push(c);
        }
    }
    out
}

fn ok(b: &B, root: NodeId, expected: &str) {
    assert_eq!(b.run(root), Ok(expected.to_string()));
}

fn err(b: &B, root: NodeId, expected: &str) {
    assert_eq!(b.run(root), Err(expected.to_string()));
}

// --- Scans and the result writer ------------------------------------------------------

#[test]
fn scans_and_literals() {
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let xs = b.scan("xs");
    ok(&b, xs, "[3,0,2]");
    let empty = b.scan("empty");
    ok(&b, empty, "[]");
    let fs = b.scan("fs");
    ok(&b, fs, "[0.0,-0.0,1.5,0.0]");
    let names = b.scan("names");
    ok(
        &b,
        names,
        "[\"b\",\"a\",\"b\",\"\\u00e9\\u2603\\ud83d\\ude00\\\"\\\\\\n\\u007f/\"]",
    );
    let grid = b.scan("grid");
    ok(&b, grid, "[[1],[],[2,3]]");
    let cube = b.scan("cube");
    ok(&b, cube, "[[[1],[]],[],[[2,3]]]");
    let one = b.lit(int(7));
    ok(&b, one, "7");
}

#[test]
fn result_json_text_is_pythons() {
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let courses = b.scan("courses");
    let title = b.field(courses, "title");
    let n = b.field(courses, "lectures");
    let count = b.aggregate("count", n);
    let root = b.project(vec![("title", title), ("n", count)], Some(courses));
    let value = Executor::new(&catalog).execute(&b.plan, root).unwrap();
    // python3: json.dumps(..., indent=2, sort_keys=True)
    let expected = "[\n  {\n    \"n\": 3,\n    \"title\": \"A\"\n  },\n  {\n    \"n\": 0,\n    \"title\": \"B\"\n  },\n  {\n    \"n\": 1,\n    \"title\": \"C\"\n  }\n]";
    assert_eq!(format_result_json(&value, b.ty(root)), expected);
    assert_eq!(
        describe_result(&b.plan, root, &catalog),
        ("result", expected.to_string())
    );
}

#[test]
fn empty_containers_and_non_finite_floats() {
    let float_list = prim_ty("float", &[false], false);
    let value = list(vec![
        Value::Float(f64::INFINITY),
        Value::Float(f64::NEG_INFINITY),
        Value::Float(f64::NAN),
        Value::Float(1e16),
        Value::Float(1.5e-7),
    ]);
    assert_eq!(
        format_result_json(&value, &float_list),
        "[\n  Infinity,\n  -Infinity,\n  NaN,\n  1e+16,\n  1.5e-07\n]"
    );
    let empty_struct = NqlType::new(struct_elem(vec![]), vec![], false);
    assert_eq!(format_result_json(&strukt(vec![]), &empty_struct), "{}");
    let nested = prim_ty("int", &[false, true], false);
    let value = list(vec![list(vec![]), Value::Null, ints(&[1])]);
    assert_eq!(
        format_result_json(&value, &nested),
        "[\n  [],\n  null,\n  [\n    1\n  ]\n]"
    );
}

#[test]
fn struct_keys_sort_by_code_point() {
    let ty = NqlType::new(
        struct_elem(vec![
            ("b", prim_ty("int", &[], false)),
            ("B", prim_ty("int", &[], false)),
            ("é", prim_ty("int", &[], false)),
            ("a_", prim_ty("int", &[], false)),
            ("a", prim_ty("int", &[], false)),
        ]),
        vec![],
        false,
    );
    let value = strukt(vec![int(1), int(2), int(3), int(4), int(5)]);
    // python3: json.dumps({"b":1,"B":2,"é":3,"a_":4,"a":5}, indent=2, sort_keys=True)
    assert_eq!(
        format_result_json(&value, &ty),
        "{\n  \"B\": 2,\n  \"a\": 5,\n  \"a_\": 4,\n  \"b\": 1,\n  \"\\u00e9\": 3\n}"
    );
}

// --- Projection, field access, lifts ---------------------------------------------------

#[test]
fn projection_with_aggregate_over_rows_of_different_sizes() {
    // courses.{title, n: count(lectures)}
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let courses = b.scan("courses");
    let title = b.field(courses, "title");
    let lectures = b.field(courses, "lectures");
    let n = b.aggregate("count", lectures);
    let root = b.project(vec![("title", title), ("n", n)], Some(courses));
    ok(
        &b,
        root,
        "[{\"n\":3,\"title\":\"A\"},{\"n\":0,\"title\":\"B\"},{\"n\":1,\"title\":\"C\"}]",
    );
}

#[test]
fn lift_with_zip_depth_one() {
    // courses.{title, w: lectures.week + 1}
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let courses = b.scan("courses");
    let title = b.field(courses, "title");
    let lectures = b.field(courses, "lectures");
    let week = b.field(lectures, "week");
    let one = b.lit(int(1));
    let one_per_course = b.lift(one, courses, 0);
    let one_per_lecture = b.lift(one_per_course, week, 1);
    let sum = b.binary("+", week, one_per_lecture);
    let root = b.project(vec![("title", title), ("w", sum)], Some(courses));
    ok(
        &b,
        root,
        "[{\"title\":\"A\",\"w\":[2,3,4]},{\"title\":\"B\",\"w\":[]},{\"title\":\"C\",\"w\":[5]}]",
    );
}

#[test]
fn lift_broadcasts_a_value_over_several_levels() {
    // The literal lifted to `cube`'s three levels at once, then added.
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let cube = b.scan("cube");
    let one = b.lit(int(10));
    let lifted = b.lift(one, cube, 0);
    let sum = b.binary("+", cube, lifted);
    ok(&b, sum, "[[[11],[]],[],[[12,13]]]");
}

#[test]
fn lift_keeps_the_producer_levels_past_the_zip() {
    // `xs` lifted to `grid`: zip 0 puts `xs` under every row of `grid`
    // (the donor's two levels, then the producer's one).
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let grid = b.scan("grid");
    let xs = b.scan("xs");
    let lifted = b.lift(xs, grid, 0);
    ok(&b, lifted, "[[[3,0,2]],[],[[3,0,2],[3,0,2]]]");
}

#[test]
fn projection_without_fields_still_gives_the_rows() {
    // courses.{}
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let courses = b.scan("courses");
    let root = b.project(vec![], Some(courses));
    ok(&b, root, "[{},{},{}]");
}

#[test]
fn struct_literal_with_lists_of_different_axes() {
    // {a: xs, b: [1, 2], c: empty}
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let xs = b.scan("xs");
    let one = b.lit(int(1));
    let two = b.lit(int(2));
    let pair = b.list_literal(vec![one, two], 0);
    let empty = b.scan("empty");
    let root = b.project(vec![("a", xs), ("b", pair), ("c", empty)], None);
    ok(&b, root, "{\"a\":[3,0,2],\"b\":[1,2],\"c\":[]}");
}

// --- List literals -----------------------------------------------------------------------

#[test]
fn list_literal_in_each_row_with_different_sizes() {
    // courses.{title, ws: [lectures.week, marks]}
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let courses = b.scan("courses");
    let title = b.field(courses, "title");
    let lectures = b.field(courses, "lectures");
    let week = b.field(lectures, "week");
    let marks = b.field(courses, "marks");
    let ws = b.list_literal(vec![week, marks], 1);
    let root = b.project(vec![("title", title), ("ws", ws)], Some(courses));
    ok(
        &b,
        root,
        "[{\"title\":\"A\",\"ws\":[[1,2,3],[1,2]]},{\"title\":\"B\",\"ws\":[[],[]]},{\"title\":\"C\",\"ws\":[[4],[3,0,9]]}]",
    );
}

#[test]
fn list_literal_keeps_null_and_error_elements() {
    // [1, five] with five null, and [1, 1 / zero].
    let mut catalog = SchemaCatalog::new();
    catalog.register("five", prim_ty("int", &[], true), Value::Null);
    catalog.register("zero", prim_ty("int", &[], false), int(0));
    let mut b = B::new(&catalog);
    let one = b.lit(int(1));
    let five = b.scan("five");
    let pair = b.list_literal(vec![one, five], 0);
    ok(&b, pair, "[1,null]");
    let zero = b.scan("zero");
    let ten = b.lit(int(10));
    let quotient = b.binary("/", ten, zero);
    let one_float = b.lit(Value::Float(1.0));
    let with_error = b.list_literal(vec![one_float, quotient], 0);
    err(&b, with_error, "division by zero");
}

// --- Filters -----------------------------------------------------------------------------

#[test]
fn filter_at_depth_one_keeps_each_row_separate() {
    // courses.lectures[week > 1]
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let courses = b.scan("courses");
    let lectures = b.field(courses, "lectures");
    let week = b.field(lectures, "week");
    let one = b.lit(int(1));
    let one = b.lift(one, lectures, 0);
    let keep = b.binary(">", week, one);
    let root = b.filter(lectures, keep);
    ok(
        &b,
        root,
        "[[{\"n\":null,\"week\":2},{\"n\":7,\"week\":3}],[],[{\"n\":null,\"week\":4}]]",
    );
}

#[test]
fn filter_inside_a_projection() {
    // courses.{title, late: lectures[week > 1]}
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let courses = b.scan("courses");
    let title = b.field(courses, "title");
    let lectures = b.field(courses, "lectures");
    let week = b.field(lectures, "week");
    let one = b.lit(int(1));
    let one = b.lift(one, lectures, 0);
    let keep = b.binary(">", week, one);
    let late = b.filter(lectures, keep);
    let root = b.project(vec![("title", title), ("late", late)], Some(courses));
    ok(
        &b,
        root,
        "[{\"late\":[{\"n\":null,\"week\":2},{\"n\":7,\"week\":3}],\"title\":\"A\"},{\"late\":[],\"title\":\"B\"},{\"late\":[{\"n\":null,\"week\":4}],\"title\":\"C\"}]",
    );
}

#[test]
fn filter_with_a_predicate_shallower_than_the_input() {
    // `grid` filtered by a predicate on its first axis only: whole rows are
    // kept or dropped, each still a list. keep = [it > 1 for each count]:
    // count(grid) per row is [1, 0, 2].
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let grid = b.scan("grid");
    let counts = b.aggregate("count", grid);
    let one = b.lit(int(0));
    let one = b.lift(one, counts, 0);
    let keep = b.binary(">", counts, one);
    let root = b.filter(grid, keep);
    ok(&b, root, "[[1],[2,3]]");
}

#[test]
fn filter_with_a_predicate_error_makes_the_list_that_error() {
    // xs[10 / it > 3]: `it` is 0 once.
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let xs = b.scan("xs");
    let ten = b.lit(int(10));
    let ten = b.lift(ten, xs, 0);
    let quotient = b.binary("/", ten, xs);
    let three = b.lit(int(3));
    let three = b.lift(three, xs, 0);
    let three = b.cast_to_float(three);
    let keep = b.binary(">", quotient, three);
    let root = b.filter(xs, keep);
    err(&b, root, "division by zero");
}

#[test]
fn filter_keeps_an_error_element_like_any_other() {
    // The error element of `10 / xs`, kept by a predicate that is true.
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let xs = b.scan("xs");
    let ten = b.lit(int(10));
    let ten = b.lift(ten, xs, 0);
    let quotient = b.binary("/", ten, xs);
    let zero = b.lit(int(0));
    let zero = b.lift(zero, xs, 0);
    let keep = b.binary(">=", xs, zero);
    let kept = b.filter(quotient, keep);
    err(&b, kept, "division by zero");
    // Dropped (`xs > 0`): the error is gone.
    let strictly = b.binary(">", xs, zero);
    let kept = b.filter(quotient, strictly);
    ok(&b, kept, "[3.3333333333333335,5.0]");
}

// --- Group ---------------------------------------------------------------------------------

#[test]
fn group_drops_the_key_fields_and_keeps_first_seen_order() {
    // group(people, by: {name})
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let people = b.scan("people");
    let name = b.field(people, "name");
    let key = b.project(vec![("name", name)], Some(people));
    let root = b.group(people, key, &["age"]);
    ok(
        &b,
        root,
        "[{\"key\":{\"name\":\"a\"},\"value\":[{\"age\":30},{\"age\":null}]},{\"key\":{\"name\":\"b\"},\"value\":[{\"age\":null}]}]",
    );
}

#[test]
fn group_inside_each_row_of_a_context() {
    // courses.{title, g: group(lectures, by: {w: week})}, then the groups.
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let courses = b.scan("courses");
    let lectures = b.field(courses, "lectures");
    let week = b.field(lectures, "week");
    let key = b.project(vec![("w", week)], Some(lectures));
    let grouped = b.group(lectures, key, &["n"]);
    ok(
        &b,
        grouped,
        "[[{\"key\":{\"w\":1},\"value\":[{\"n\":5}]},{\"key\":{\"w\":2},\"value\":[{\"n\":null}]},{\"key\":{\"w\":3},\"value\":[{\"n\":7}]}],[],[{\"key\":{\"w\":4},\"value\":[{\"n\":null}]}]]",
    );
}

#[test]
fn group_on_a_key_with_no_rows_and_with_several_fields() {
    // group(flatten(courses.lectures), by: {w: n}): `n` is optional, so
    // the key holds null; null keys group together.
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let courses = b.scan("courses");
    let lectures = b.field(courses, "lectures");
    let flat = b.flatten(lectures, 0);
    let n = b.field(flat, "n");
    let key = b.project(vec![("n", n)], Some(flat));
    let grouped = b.group(flat, key, &["week"]);
    ok(
        &b,
        grouped,
        "[{\"key\":{\"n\":5},\"value\":[{\"week\":1}]},{\"key\":{\"n\":null},\"value\":[{\"week\":2},{\"week\":4}]},{\"key\":{\"n\":7},\"value\":[{\"week\":3}]}]",
    );
}

#[test]
fn group_keys_treat_zero_and_negative_zero_alike() {
    // A table with a float key: [0.0, -0.0, 1.5, 0.0, NaN, NaN].
    let mut catalog = SchemaCatalog::new();
    let row = struct_elem(vec![
        ("k", prim_ty("float", &[], false)),
        ("i", prim_ty("int", &[], false)),
    ]);
    let rows = [0.0, -0.0, 1.5, 0.0, f64::NAN, f64::NAN, -0.0]
        .iter()
        .enumerate()
        .map(|(i, k)| strukt(vec![Value::Float(*k), int(i as i64)]))
        .collect();
    catalog.register("rows", ty(row, &[false], false), list(rows));
    let mut b = B::new(&catalog);
    let rows = b.scan("rows");
    let k = b.field(rows, "k");
    let key = b.project(vec![("k", k)], Some(rows));
    let grouped = b.group(rows, key, &["i"]);
    // The group shows the first key seen: 0.0, not -0.0; NaNs are one group.
    ok(
        &b,
        grouped,
        "[{\"key\":{\"k\":0.0},\"value\":[{\"i\":0},{\"i\":1},{\"i\":3},{\"i\":6}]},{\"key\":{\"k\":1.5},\"value\":[{\"i\":2}]},{\"key\":{\"k\":NaN},\"value\":[{\"i\":4},{\"i\":5}]}]",
    );
    // The first key seen may be -0.0.
    let mut catalog = SchemaCatalog::new();
    let row = struct_elem(vec![("k", prim_ty("float", &[], false))]);
    catalog.register(
        "rows",
        ty(row, &[false], false),
        list(vec![
            strukt(vec![Value::Float(-0.0)]),
            strukt(vec![Value::Float(0.0)]),
        ]),
    );
    let mut b = B::new(&catalog);
    let rows = b.scan("rows");
    let k = b.field(rows, "k");
    let key = b.project(vec![("k", k)], Some(rows));
    let grouped = b.group(rows, key, &[]);
    ok(&b, grouped, "[{\"key\":{\"k\":-0.0},\"value\":[{},{}]}]");
}

#[test]
fn group_keys_may_hold_lists_and_texts() {
    // Key `{ws: [week, n]}`-like: a key struct with a list field, and keys
    // are compared element by element.
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let courses = b.scan("courses");
    let marks = b.field(courses, "marks");
    let key = b.project(vec![("m", marks)], Some(courses));
    let grouped = b.group(courses, key, &["title"]);
    ok(
        &b,
        grouped,
        "[{\"key\":{\"m\":[1,2]},\"value\":[{\"title\":\"A\"}]},{\"key\":{\"m\":[]},\"value\":[{\"title\":\"B\"}]},{\"key\":{\"m\":[3,0,9]},\"value\":[{\"title\":\"C\"}]}]",
    );
}

#[test]
fn group_with_an_error_key_is_that_error() {
    // group(people, by: {q: 10 / (age ?? 0)}) fails for the person with age 0.
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let people = b.scan("people");
    let age = b.field(people, "age");
    let zero = b.lit(int(0));
    let zero = b.lift(zero, people, 0);
    let age_or_zero = b.coalesce(age, zero);
    let ten = b.lit(int(10));
    let ten = b.lift(ten, people, 0);
    let quotient = b.binary("/", ten, age_or_zero);
    let key = b.project(vec![("q", quotient)], Some(people));
    let grouped = b.group(people, key, &["name"]);
    err(&b, grouped, "division by zero");
}

#[test]
fn group_rows_with_error_values() {
    let key = |n: i64| strukt(vec![int(n)]);
    let row = |n: i64| strukt(vec![int(n), int(n * 10)]);
    // An error row joins its key's group as it is.
    let rows = list(vec![row(1), error("row"), row(3)]);
    let keys = list(vec![key(1), key(1), key(3)]);
    assert_eq!(
        group_rows(&rows, &keys, &[1]),
        list(vec![
            strukt(vec![
                key(1),
                list(vec![strukt(vec![int(10)]), error("row")])
            ]),
            strukt(vec![key(3), list(vec![strukt(vec![int(30)])])]),
        ])
    );
    // An error anywhere in the keys is the result.
    let keys = list(vec![key(1), strukt(vec![error("key")]), key(3)]);
    assert_eq!(group_rows(&rows, &keys, &[1]), error("key"));
    // A rows or keys list that is an error as a whole is the result, the
    // rows' first.
    assert_eq!(
        group_rows(&error("rows"), &error("keys"), &[]),
        error("rows")
    );
    assert_eq!(group_rows(&rows, &error("keys"), &[]), error("keys"));
    // No rows, no groups.
    assert_eq!(group_rows(&list(vec![]), &list(vec![]), &[]), list(vec![]));
}

// --- Flatten ----------------------------------------------------------------------------------

#[test]
fn flatten_concatenates_nested_lists() {
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    // flatten(courses.lectures)
    let courses = b.scan("courses");
    let lectures = b.field(courses, "lectures");
    let flat = b.flatten(lectures, 0);
    ok(
        &b,
        flat,
        "[{\"n\":5,\"week\":1},{\"n\":null,\"week\":2},{\"n\":7,\"week\":3},{\"n\":null,\"week\":4}]",
    );
    // flatten(grid), flatten(cube)
    let grid = b.scan("grid");
    let flat = b.flatten(grid, 0);
    ok(&b, flat, "[1,2,3]");
    let cube = b.scan("cube");
    let flat = b.flatten(cube, 0);
    ok(&b, flat, "[1,2,3]");
}

#[test]
fn flatten_at_depth_one_flattens_per_row() {
    // The two inner axes of `cube`, once per row of its first axis.
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let cube = b.scan("cube");
    let flat = b.flatten(cube, 1);
    ok(&b, flat, "[[1],[],[2,3]]");
}

#[test]
fn flatten_skips_null_inner_lists_and_passes_errors() {
    let mut catalog = SchemaCatalog::new();
    catalog.register(
        "nested",
        prim_ty("int", &[false, true], false),
        list(vec![ints(&[1, 2]), Value::Null, ints(&[])]),
    );
    catalog.register(
        "deep",
        prim_ty("int", &[false, false, true], false),
        list(vec![
            list(vec![ints(&[1]), Value::Null]),
            list(vec![Value::Null, ints(&[2, 3])]),
            list(vec![]),
        ]),
    );
    let mut b = B::new(&catalog);
    let nested = b.scan("nested");
    let flat = b.flatten(nested, 0);
    ok(&b, flat, "[1,2]");
    let deep = b.scan("deep");
    let flat = b.flatten(deep, 0);
    ok(&b, flat, "[1,2,3]");
    let flat = b.flatten(deep, 1);
    ok(&b, flat, "[[1],[2,3],[]]");
}

#[test]
fn concatenate_axes_with_error_values() {
    // A nested list that is an error value makes the whole result that error.
    let value = list(vec![ints(&[1]), error("inner"), ints(&[2])]);
    assert_eq!(concatenate_axes(&value, 2), error("inner"));
    // An error as the whole list is the result, at any depth.
    assert_eq!(concatenate_axes(&error("all"), 1), error("all"));
    assert_eq!(concatenate_axes(&error("all"), 3), error("all"));
    // Three levels, with a null and an empty list in between.
    let value = list(vec![
        list(vec![ints(&[1, 2]), Value::Null]),
        list(vec![]),
        list(vec![ints(&[])]),
    ]);
    assert_eq!(concatenate_axes(&value, 3), ints(&[1, 2]));
    assert_eq!(
        concatenate_axes(&value, 2),
        list(vec![ints(&[1, 2]), Value::Null, ints(&[])])
    );
    assert_eq!(concatenate_axes(&value, 1), value);
    // An error element inside the last list is kept as an element.
    let value = list(vec![list(vec![int(1), error("e")])]);
    assert_eq!(concatenate_axes(&value, 2), list(vec![int(1), error("e")]));
}

// --- Aggregates -----------------------------------------------------------------------------------

#[test]
fn aggregates_of_rows_with_no_elements() {
    // courses.{title, s: sum(marks), lo: min(marks), a: avg(marks)}
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let courses = b.scan("courses");
    let title = b.field(courses, "title");
    let marks = b.field(courses, "marks");
    let sum = b.aggregate("sum", marks);
    let min = b.aggregate("min", marks);
    let as_float = b.cast_to_float(marks);
    let avg = b.aggregate("avg", as_float);
    let root = b.project(
        vec![("title", title), ("s", sum), ("lo", min), ("a", avg)],
        Some(courses),
    );
    ok(
        &b,
        root,
        "[{\"a\":1.5,\"lo\":1,\"s\":3,\"title\":\"A\"},{\"a\":null,\"lo\":null,\"s\":0,\"title\":\"B\"},{\"a\":4.0,\"lo\":0,\"s\":12,\"title\":\"C\"}]",
    );
}

#[test]
fn aggregates_of_a_whole_empty_list() {
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let empty = b.scan("empty");
    for (name, expected) in [
        ("min", "null"),
        ("max", "null"),
        ("avg", "null"),
        ("sum", "0"),
        ("count", "0"),
    ] {
        let operand = if name == "avg" {
            b.cast_to_float(empty)
        } else {
            empty
        };
        let root = b.aggregate(name, operand);
        ok(&b, root, expected);
    }
    let single = b.aggregate("single", empty);
    err(
        &b,
        single,
        "single needs exactly one element, got 0 elements",
    );
    let xs = b.scan("xs");
    let single = b.aggregate("single", xs);
    err(
        &b,
        single,
        "single needs exactly one element, got 3 elements",
    );
}

#[test]
fn single_of_one_element() {
    // single(xs[it = 3])
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let xs = b.scan("xs");
    let three = b.lit(int(3));
    let three = b.lift(three, xs, 0);
    let keep = b.binary("=", xs, three);
    let kept = b.filter(xs, keep);
    let root = b.aggregate("single", kept);
    ok(&b, root, "3");
}

#[test]
fn aggregate_over_an_error_element_is_that_error_unless_it_takes_them() {
    // sum(xs.(10 / it)) fails; count(xs.(10 / it)) is 3.
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let xs = b.scan("xs");
    let ten = b.lit(int(10));
    let ten = b.lift(ten, xs, 0);
    let quotient = b.binary("/", ten, xs);
    let sum = b.aggregate("sum", quotient);
    err(&b, sum, "division by zero");
    let count = b.aggregate("count", quotient);
    ok(&b, count, "3");
    let min = b.aggregate("min", quotient);
    err(&b, min, "division by zero");
}

#[test]
fn any_and_all_let_a_deciding_element_win_over_an_error() {
    // Python: any(xs.(10 / it > 3)) is true, all(...) is `division by zero`,
    // any(xs.(10 / it > 30)) is `division by zero`, all(... and it > 0) is
    // false, any/all of `... or it >= 0` are true.
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let xs = b.scan("xs");
    let ten = b.lit(int(10));
    let ten = b.lift(ten, xs, 0);
    let quotient = b.binary("/", ten, xs);
    let constant = |b: &mut B, n: i64| {
        let c = b.lit(int(n));
        let c = b.lift(c, xs, 0);
        b.cast_to_float(c)
    };
    let three = constant(&mut b, 3);
    let big = b.binary(">", quotient, three);
    let any = b.aggregate("any", big);
    ok(&b, any, "true");
    let all = b.aggregate("all", big);
    err(&b, all, "division by zero");
    let thirty = constant(&mut b, 30);
    let huge = b.binary(">", quotient, thirty);
    let any = b.aggregate("any", huge);
    err(&b, any, "division by zero");
    let zero = b.lit(int(0));
    let zero = b.lift(zero, xs, 0);
    let non_negative = b.binary(">=", xs, zero);
    let either = b.binary("or", big, non_negative);
    let any = b.aggregate("any", either);
    ok(&b, any, "true");
    let all = b.aggregate("all", either);
    ok(&b, all, "true");
    let positive = b.binary(">", xs, zero);
    let both = b.binary("and", big, positive);
    let all = b.aggregate("all", both);
    ok(&b, all, "false");
}

// --- Operators ----------------------------------------------------------------------------------

#[test]
fn operators_apply_pointwise_with_lifted_operands() {
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let xs = b.scan("xs");
    let negated = b.unary("-", xs);
    ok(&b, negated, "[-3,0,-2]");
    let one = b.lit(int(1));
    let one = b.lift(one, xs, 0);
    let big = b.binary(">", xs, one);
    let not = b.unary("not", big);
    ok(&b, not, "[false,true,false]");
    let cast_to_float = b.cast_to_float(xs);
    let half = b.lit(Value::Float(1.5));
    let half = b.lift(half, xs, 0);
    let sum = b.binary("+", cast_to_float, half);
    ok(&b, sum, "[4.5,1.5,3.5]");
    let ones = b.scan("ones");
    let ones = b.lift(ones, xs, 0);
    let plus = b.binary("+", xs, ones);
    ok(&b, plus, "[4,1,3]");
}

#[test]
fn division_by_zero_is_raised_only_if_the_result_holds_it() {
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let xs = b.scan("xs");
    let ten = b.lit(int(10));
    let ten = b.lift(ten, xs, 0);
    let quotient = b.binary("/", ten, xs);
    // xs.(1 / it)
    err(&b, quotient, "division by zero");
    // xs.{a: 10 / it, b: it}.b
    let projected = b.project(vec![("a", quotient), ("b", xs)], Some(xs));
    let b_field = b.field(projected, "b");
    ok(&b, b_field, "[3,0,2]");
    let a_field = b.field(projected, "a");
    err(&b, a_field, "division by zero");
    // count of the list holding it
    let count = b.aggregate("count", quotient);
    ok(&b, count, "3");
}

#[test]
fn and_or_let_a_deciding_side_win_over_an_error() {
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let xs = b.scan("xs");
    let ten = b.lit(int(10));
    let ten = b.lift(ten, xs, 0);
    let quotient = b.binary("/", ten, xs);
    let three = b.lit(int(3));
    let three = b.lift(three, xs, 0);
    let three = b.cast_to_float(three);
    let big = b.binary(">", quotient, three);
    let compare = |b: &mut B, symbol: &str, constant: i64, op: &str| {
        let c = b.lit(int(constant));
        let c = b.lift(c, xs, 0);
        let left = b.binary(symbol, xs, c);
        b.binary(op, left, big)
    };
    // xs.(it > 1 and 10 / it > 3)
    let r = compare(&mut b, ">", 1, "and");
    ok(&b, r, "[true,false,true]");
    // xs.(it > 5 or 10 / it > 3): the error where `it` is 0 is not decided.
    let r = compare(&mut b, ">", 5, "or");
    err(&b, r, "division by zero");
    // xs.(it > 0 and 10 / it > 3)
    let r = compare(&mut b, ">", 0, "and");
    ok(&b, r, "[true,false,true]");
    // xs.(it > 5 and 10 / it > 3): false decides `and`.
    let r = compare(&mut b, ">", 5, "and");
    ok(&b, r, "[false,false,false]");
}

#[test]
fn logical_operators_on_whole_lists_that_are_null_or_errors() {
    // Where only one side is a list, the whole list on the other side being
    // null gives null, being an error gives the error; the kernel is not called.
    let functions = function_catalog();
    let op = functions.binary_operator("and");
    let kernel = op.signatures[0].kernel;
    let cases: Vec<(Value, Value, Value)> = vec![
        (Value::Null, list(vec![Value::Bool(true)]), Value::Null),
        (list(vec![Value::Bool(true)]), Value::Null, Value::Null),
        (error("boom"), list(vec![Value::Bool(true)]), error("boom")),
        (list(vec![Value::Bool(true)]), error("boom"), error("boom")),
        (error("one"), error("two"), error("one")),
        (Value::Null, Value::Null, Value::Null),
        (
            list(vec![Value::Bool(true), Value::Null, error("e")]),
            list(vec![
                Value::Bool(false),
                Value::Bool(false),
                Value::Bool(false),
            ]),
            list(vec![
                Value::Bool(false),
                Value::Bool(false),
                Value::Bool(false),
            ]),
        ),
        (
            list(vec![list(vec![Value::Bool(true)]), Value::Null]),
            list(vec![Value::Null, list(vec![Value::Bool(true)])]),
            list(vec![Value::Null, Value::Null]),
        ),
    ];
    for (left, right, expected) in cases {
        assert_eq!(
            logical_pointwise(&left, &right, kernel),
            expected,
            "{left:?} and {right:?}"
        );
    }
}

#[test]
fn per_element_gives_the_first_error_left_to_right_over_null() {
    let add = |a: &Value, b: &Value| -> Value {
        per_element(&[a, b], &|operands| match (operands[0], operands[1]) {
            (Value::Int(x), Value::Int(y)) => Ok(int(x + y)),
            _ => panic!(),
        })
    };
    // An error beats a null, left or right.
    assert_eq!(add(&Value::Null, &error("e")), error("e"));
    assert_eq!(add(&error("e"), &Value::Null), error("e"));
    assert_eq!(add(&error("l"), &error("r")), error("l"));
    // A whole list that is null or an error against a list gives that.
    assert_eq!(add(&Value::Null, &ints(&[1])), Value::Null);
    assert_eq!(add(&ints(&[1]), &error("e")), error("e"));
    // Elements: null and error side by side, the error wins; lists nest.
    assert_eq!(
        add(
            &list(vec![Value::Null, int(1)]),
            &list(vec![error("e"), int(2)])
        ),
        list(vec![error("e"), int(3)])
    );
    assert_eq!(
        add(
            &list(vec![ints(&[1]), Value::Null]),
            &list(vec![ints(&[2]), ints(&[])])
        ),
        list(vec![ints(&[3]), Value::Null])
    );
    // A failing kernel gives an error value.
    let fail = per_element(&[&int(1)], &|_| Err("nope".to_string()));
    assert_eq!(fail, error("nope"));
}

// --- Optional values ---------------------------------------------------------------------------------

fn optional_catalog() -> SchemaCatalog {
    crate::stdlib::corpus::load_catalogs(include_str!("../../../../corpus/corpus.json"))
        .remove("optional")
        .expect("the optional catalog")
}

#[test]
fn coalesce_and_has_value_over_a_list_with_null_elements() {
    // marks.(it ?? 0) and marks.(has_value(it)), on marks = [6, null, 8].
    let catalog = optional_catalog();
    let mut b = B::new(&catalog);
    let marks = b.scan("marks");
    let zero = b.lit(int(0));
    let zero = b.lift(zero, marks, 0);
    let coalesced = b.coalesce(marks, zero);
    ok(&b, coalesced, "[6,0,8]");
    let has = b.has_value(marks, 1);
    ok(&b, has, "[true,false,true]");
}

#[test]
fn assert_present_raises_on_null_and_passes_the_rest() {
    let catalog = optional_catalog();
    let mut b = B::new(&catalog);
    // marks.(it!)
    let marks = b.scan("marks");
    let asserted = b.assert_present(marks, 1);
    err(&b, asserted, "'!' found null");
    // five!, mark!
    let five = b.scan("five");
    let five = b.assert_present(five, 0);
    ok(&b, five, "5");
    let mark = b.scan("mark");
    let mark = b.assert_present(mark, 0);
    err(&b, mark, "'!' found null");
    // An error value inside the null check, at the wrong depth, is not
    // raised: `marks!` at depth 0 on a present list does nothing.
}

#[test]
fn single_values_and_list_literal_with_an_optional() {
    // [1, 2, five]
    let catalog = optional_catalog();
    let mut b = B::new(&catalog);
    let one = b.lit(int(1));
    let two = b.lit(int(2));
    let five = b.scan("five");
    let root = b.list_literal(vec![one, two, five], 0);
    ok(&b, root, "[1,2,5]");
    let mark = b.scan("mark");
    let root = b.list_literal(vec![one, mark], 0);
    ok(&b, root, "[1,null]");
}

/// A plan of two nodes at the types given, with the values of the scans.
fn two_scans(
    left: (NqlType, Value),
    right: (NqlType, Value),
) -> (SchemaCatalog, Plan, NodeId, NodeId) {
    let mut catalog = SchemaCatalog::new();
    catalog.register("left", left.0.clone(), left.1);
    catalog.register("right", right.0.clone(), right.1);
    let mut plan = Plan::new();
    let l = plan.add(NodeKind::Scan { key: "left".into() }, left.0);
    let r = plan.add(
        NodeKind::Scan {
            key: "right".into(),
        },
        right.0,
    );
    (catalog, plan, l, r)
}

#[test]
fn coalesce_with_a_whole_list_that_is_null_or_an_error() {
    // Two lists on one axis, as `value ?? fallback` over rows: a value list
    // that is null as a whole gives null there (its rows do not exist), even
    // where the fallback has rows; a fallback list that is null as a whole
    // does too; an error list on either side is that error.
    let axis = Axis::new(Alignment::catalog("t"), true);
    let value_type = NqlType::new(elem("int"), vec![axis.clone()], true);
    let fallback_type = NqlType::new(elem("int"), vec![axis.clone()], false);
    let run = |value: Value, fallback: Value| -> Value {
        let (catalog, mut plan, l, r) = two_scans(
            (value_type.clone(), value),
            (fallback_type.clone(), fallback),
        );
        let root = plan.add(
            NodeKind::Coalesce {
                value: l,
                fallback: r,
            },
            NqlType::new(elem("int"), vec![axis.clone()], false),
        );
        // Evaluate without the final error check.
        let executor = Executor::new(&catalog);
        let mut values: Vec<Option<Value>> = vec![None; plan.len()];
        for id in [l, r, root] {
            let v = executor.eval(&plan, id, &values);
            values[id.index()] = Some(v);
        }
        values[root.index()].take().unwrap()
    };
    let l = |items: Vec<Value>| list(items);
    assert_eq!(
        run(l(vec![int(1), Value::Null]), ints(&[7, 8])),
        ints(&[1, 8])
    );
    assert_eq!(run(Value::Null, ints(&[7, 8])), Value::Null);
    assert_eq!(run(l(vec![int(1)]), Value::Null), Value::Null);
    assert_eq!(run(error("v"), ints(&[7])), error("v"));
    assert_eq!(run(l(vec![Value::Null]), error("f")), error("f"));
    assert_eq!(run(error("v"), error("f")), error("v"));
    // The fallback's error element matters only where the value is null.
    assert_eq!(
        run(l(vec![int(1), Value::Null]), l(vec![error("f"), int(9)])),
        ints(&[1, 9])
    );
    assert_eq!(
        run(l(vec![Value::Null, int(1)]), l(vec![error("f"), int(9)])),
        l(vec![error("f"), int(1)])
    );
}

#[test]
fn has_value_with_a_whole_list_that_is_null_or_an_error() {
    // has_value at depth 1 over a list of optionals.
    let axis = Axis::new(Alignment::catalog("t"), true);
    let operand_type = NqlType::new(elem("int"), vec![axis.clone()], true);
    let run = |value: Value| -> Value {
        let mut catalog = SchemaCatalog::new();
        catalog.register("v", operand_type.clone(), value);
        let mut plan = Plan::new();
        let v = plan.add(NodeKind::Scan { key: "v".into() }, operand_type.clone());
        let root = plan.add(
            NodeKind::HasValue { operand: v },
            NqlType::new(Element::bool(), vec![axis.clone()], false),
        );
        let executor = Executor::new(&catalog);
        let mut values: Vec<Option<Value>> = vec![None; plan.len()];
        for id in [v, root] {
            let value = executor.eval(&plan, id, &values);
            values[id.index()] = Some(value);
        }
        values[root.index()].take().unwrap()
    };
    assert_eq!(
        run(list(vec![int(1), Value::Null, error("e")])),
        list(vec![Value::Bool(true), Value::Bool(false), error("e")])
    );
    // The whole list null: the rows do not exist, so the result is null.
    assert_eq!(run(Value::Null), Value::Null);
    assert_eq!(run(error("e")), error("e"));
}

#[test]
fn has_value_at_depth_zero_on_an_optional_struct_and_a_null_list() {
    // `ys: int @ (optional#5 ?)` null: has_value(ys) at depth 0.
    let axis = Axis::new(Alignment::catalog("t"), true);
    let operand_type = NqlType::new(elem("int"), vec![axis.clone()], false);
    let mut catalog = SchemaCatalog::new();
    catalog.register("ys", operand_type.clone(), Value::Null);
    let mut b = B::new(&catalog);
    let ys = b.scan("ys");
    let has = b.has_value(ys, 0);
    ok(&b, has, "false");
    let asserted = b.assert_present(ys, 0);
    err(&b, asserted, "'!' found null");
}

// --- Errors raised in order ----------------------------------------------------------------------------

#[test]
fn the_first_error_in_the_result_is_raised() {
    // Python: {a: 10 // zero, b: 10 % zero} is `division by zero`, with the
    // fields the other way round `modulo by zero`; likewise a list literal.
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let zero = b.scan("zero");
    let ten = b.lit(int(10));
    let division = b.binary("//", ten, zero);
    let modulo = b.binary("%", ten, zero);
    let both = b.project(vec![("a", division), ("b", modulo)], None);
    err(&b, both, "division by zero");
    let both = b.project(vec![("b", modulo), ("a", division)], None);
    err(&b, both, "modulo by zero");
    let pair = b.list_literal(vec![division, modulo], 0);
    err(&b, pair, "division by zero");
    let pair = b.list_literal(vec![modulo, division], 0);
    err(&b, pair, "modulo by zero");
}

#[test]
fn unreachable_nodes_are_not_evaluated() {
    // A node that would fail, but the root does not read it.
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let zero = b.scan("zero");
    let ten = b.lit(int(10));
    let _failing = b.binary("/", ten, zero);
    let xs = b.scan("xs");
    ok(&b, xs, "[3,0,2]");
    // A scan of a name the catalog lacks, never read.
    b.add(
        NodeKind::Scan {
            key: "missing".into(),
        },
        prim_ty("int", &[], false),
    );
    ok(&b, xs, "[3,0,2]");
}

#[test]
fn first_error_walks_struct_fields_then_list_elements() {
    let value = strukt(vec![list(vec![int(1), error("second")]), error("third")]);
    assert_eq!(
        first_error(&value).map(|m| m.to_string()),
        Some("second".to_string())
    );
    assert_eq!(first_error(&ints(&[1, 2])), None);
}

// --- post_order -------------------------------------------------------------------------------------------

#[test]
fn post_order_visits_children_in_slot_order_once() {
    let catalog = t_catalog();
    let mut b = B::new(&catalog);
    let courses = b.scan("courses");
    let title = b.field(courses, "title");
    let lectures = b.field(courses, "lectures");
    let n = b.aggregate("count", lectures);
    let root = b.project(vec![("title", title), ("n", n)], Some(courses));
    let unused = b.scan("xs");
    let order = post_order(&b.plan, root);
    assert_eq!(order, vec![courses, title, lectures, n, root]);
    assert!(!order.contains(&unused));
}

#[test]
fn post_order_of_a_long_chain_does_not_overflow_the_stack() {
    let mut plan = Plan::new();
    let ty = prim_ty("int", &[], false);
    let mut node = plan.add(NodeKind::Literal { value: int(0) }, ty.clone());
    let op = function_catalog().binary_operator("+");
    let one = plan.add(NodeKind::Literal { value: int(1) }, ty.clone());
    for _ in 0..100_000 {
        node = plan.add(
            NodeKind::BinaryExpr {
                signature: OpSignature::new(op.clone(), 0),
                left: node,
                right: one,
            },
            ty.clone(),
        );
    }
    let order = post_order(&plan, node);
    assert_eq!(order.len(), 100_002);
    let catalog = SchemaCatalog::new();
    assert_eq!(
        Executor::new(&catalog).execute(&plan, node),
        Ok(int(100_000))
    );
}

// --- apply_per_row ------------------------------------------------------------------------------------

#[test]
fn apply_per_row_walks_lists_in_parallel_and_stops_at_null_and_error() {
    let pair = |row: &[&Value]| list(vec![row[0].clone(), row[1].clone()]);
    let a = ints(&[1, 2]);
    let b = ints(&[3, 4]);
    // Depth 0 calls the function on the values as they are.
    assert_eq!(
        apply_per_row(0, &[&a, &b], &mut |row| pair(row)),
        list(vec![ints(&[1, 2]), ints(&[3, 4])])
    );
    // Depth 1 pairs the elements.
    assert_eq!(
        apply_per_row(1, &[&a, &b], &mut |row| pair(row)),
        list(vec![ints(&[1, 3]), ints(&[2, 4])])
    );
    // An error beats a null, and either beats the rows.
    assert_eq!(
        apply_per_row(1, &[&Value::Null, &error("e")], &mut |row| pair(row)),
        error("e")
    );
    assert_eq!(
        apply_per_row(1, &[&a, &Value::Null], &mut |row| pair(row)),
        Value::Null
    );
    // Deeper: a null inner list gives null there only.
    let nested = list(vec![ints(&[1]), Value::Null, ints(&[])]);
    let other = list(vec![ints(&[5]), ints(&[6]), ints(&[])]);
    assert_eq!(
        apply_per_row(2, &[&nested, &other], &mut |row| pair(row)),
        list(vec![list(vec![ints(&[1, 5])]), Value::Null, list(vec![])])
    );
}
