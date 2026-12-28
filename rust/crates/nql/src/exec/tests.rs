//! Tests of the executor on hand-built plans. Each plan is the one Python
//! prints for the query in its comment, on the catalog of [`catalog`] built the
//! same way in Python; the expected result is Python's, without whitespace.
//!
//! These need no function but the core's nodes; [`stdlib_functions`] has those
//! that call the default catalog's functions.

#[cfg(feature = "stdlib")]
mod stdlib_functions;

use super::*;
use crate::plan::test_support::{
    TestTypes, axis, bool_type, float_type, int_type, lists, optional, optional_axis, struct_of,
    text_type,
};
use crate::types::alignment::{Alignment, Minted, Origin};
use crate::types::cardinality::{Axis, Cardinality};
use crate::types::nql_type::{
    FieldDef, Kind, PrimitiveType, StructType, common_type, effective_field_type,
    relative_field_type,
};
use crate::types::value::{TypeValue, TypeValueKind};

// --- Values ------------------------------------------------------------------

fn null() -> Value {
    Value::Null
}

fn int(n: i64) -> Value {
    Scalar::Int(n).into()
}

fn float(x: f64) -> Value {
    Scalar::Float(x).into()
}

fn text(s: &str) -> Value {
    Scalar::Text(s.into()).into()
}

fn list(items: Vec<Value>) -> Value {
    Value::List(items.into())
}

fn ints(items: &[i64]) -> Value {
    list(items.iter().map(|&n| int(n)).collect())
}

fn strukt(fields: Vec<Value>) -> Value {
    Value::Struct(fields.into())
}

fn int_type_value(optional: bool) -> TypeValue {
    TypeValue {
        kind: TypeValueKind::Primitive(PrimitiveType::from_name("int")),
        optional,
    }
}

fn list_type_value(item: TypeValue) -> TypeValue {
    TypeValue {
        kind: TypeValueKind::List(Box::new(item)),
        optional: false,
    }
}

// --- The catalog -------------------------------------------------------------

fn type_type() -> NqlType {
    NqlType {
        kind: Kind::Primitive(PrimitiveType::Type),
        optional: false,
    }
}

fn catalog() -> SchemaCatalog {
    let mut c = SchemaCatalog::new();
    let xs_axis = axis("xs");
    c.register("zero", int_type(), int(0));
    c.register("five", optional(int_type()), null());
    let nolist = optional_axis(&axis("nolist"));
    c.register("nolist", lists(int_type(), &[&nolist]), null());
    c.register("xs", lists(int_type(), &[&xs_axis]), ints(&[3, 0, 2]));

    // Floats with both zeros and two NaNs.
    let fs = struct_of(&[("x", float_type()), ("n", int_type())]);
    let floats = [-0.0, 1.5, f64::NAN, 0.0, f64::NAN];
    let rows = floats.iter().zip(0..);
    c.register(
        "fs",
        lists(fs, &[&axis("fs")]),
        list(rows.map(|(&x, n)| strukt(vec![float(x), int(n)])).collect()),
    );

    // Rows that are null.
    let maybe = optional(struct_of(&[("n", int_type())]));
    c.register(
        "maybes",
        lists(maybe.clone(), &[&axis("maybes")]),
        list(vec![
            strukt(vec![int(2)]),
            null(),
            strukt(vec![int(0)]),
            null(),
        ]),
    );
    c.register(
        "nobodies",
        lists(maybe, &[&axis("nobodies")]),
        list(vec![null(), null()]),
    );

    // Rows of optional values and optional lists.
    let item = struct_of(&[("k", int_type()), ("v", optional(int_type()))]);
    let (xs, ys) = (axis("rows.xs"), axis("rows.ys"));
    let (zz, inner) = (axis("rows.zz"), axis("rows.zz.inner"));
    let row = struct_of(&[
        ("a", optional(int_type())),
        ("xs", lists(int_type(), &[&optional_axis(&xs)])),
        ("ys", lists(item, &[&optional_axis(&ys)])),
        (
            "zz",
            lists(int_type(), &[&optional_axis(&zz), &optional_axis(&inner)]),
        ),
    ]);
    let pair = |k: i64, v: Value| strukt(vec![int(k), v]);
    c.register(
        "rows",
        lists(row, &[&axis("rows")]),
        list(vec![
            strukt(vec![
                int(1),
                ints(&[1, 2, 3]),
                list(vec![pair(1, int(5)), pair(2, null()), pair(1, null())]),
                list(vec![ints(&[1]), null(), ints(&[2, 3])]),
            ]),
            strukt(vec![null(), null(), null(), null()]),
            strukt(vec![int(0), ints(&[]), list(vec![]), list(vec![])]),
            strukt(vec![
                int(7),
                ints(&[4]),
                list(vec![pair(3, int(1))]),
                list(vec![null(), ints(&[])]),
            ]),
        ]),
    );

    // Types as values.
    let typed = struct_of(&[("t", type_type()), ("n", int_type())]);
    let types = [
        int_type_value(false),
        int_type_value(true),
        list_type_value(int_type_value(false)),
        int_type_value(false),
        list_type_value(int_type_value(true)),
    ];
    let rows = types.into_iter().zip(1..);
    c.register(
        "types",
        lists(typed, &[&axis("types")]),
        list(
            rows.map(|(t, n)| strukt(vec![Scalar::Type(t).into(), int(n)]))
                .collect(),
        ),
    );

    // Courses of different sizes, one empty.
    let tags = lists(int_type(), &[&axis("courses.lectures.tags")]);
    let lecture = struct_of(&[("week", int_type()), ("tags", tags)]);
    let course = struct_of(&[
        ("title", text_type()),
        ("lectures", lists(lecture, &[&axis("courses.lectures")])),
    ]);
    let lecture = |week: i64, tags: &[i64]| strukt(vec![int(week), ints(tags)]);
    c.register(
        "courses",
        lists(course, &[&axis("courses")]),
        list(vec![
            strukt(vec![
                text("A"),
                list(vec![lecture(1, &[1, 2]), lecture(2, &[])]),
            ]),
            strukt(vec![text("B"), list(vec![])]),
            strukt(vec![text("C"), list(vec![lecture(4, &[9])])]),
        ]),
    );
    c
}

// --- Plans -------------------------------------------------------------------

/// A list's new alignment, as the operator `minted` mints it.
fn minted(minted: Minted, optional: bool) -> Axis {
    Axis {
        alignment: Alignment::new(Origin::Minted(minted)),
        optional,
    }
}

/// Builds a plan node by node, working out each node's type as the LQP builder
/// does; [`Plan::add`] checks it.
struct B<'a> {
    plan: Plan,
    catalog: &'a SchemaCatalog,
}

impl<'a> B<'a> {
    fn new(catalog: &'a SchemaCatalog) -> B<'a> {
        B {
            plan: Plan::new(),
            catalog,
        }
    }

    fn ty(&self, id: NodeId) -> NqlType {
        self.plan.output_type(id).clone()
    }

    fn context(&self, id: NodeId, depth: usize) -> Cardinality {
        self.ty(id).cardinality()[..depth].to_vec()
    }

    fn add(&mut self, kind: NodeKind, output_type: NqlType) -> NodeId {
        self.plan.add(kind, output_type)
    }

    fn scan(&mut self, key: &str) -> NodeId {
        let nql_type = self.catalog.get_type(key).expect("a catalog entry").clone();
        self.add(NodeKind::Scan { key: key.into() }, nql_type)
    }

    fn literal(&mut self, value: Scalar) -> NodeId {
        let nql_type = match value {
            Scalar::Int(_) => int_type(),
            Scalar::Float(_) => float_type(),
            Scalar::Text(_) => text_type(),
            Scalar::Bool(_) => bool_type(),
            Scalar::Type(_) => type_type(),
        };
        self.add(NodeKind::Literal { value }, nql_type)
    }

    fn int(&mut self, n: i64) -> NodeId {
        self.literal(Scalar::Int(n))
    }

    fn field(&mut self, producer: NodeId, name: &str) -> NodeId {
        let producer_type = self.ty(producer);
        let field = producer_type.struct_element().field(name);
        let field_type = &field.expect("a field").field_type;
        let output_type = effective_field_type(field_type, &producer_type);
        let kind = NodeKind::FieldAccess {
            producer,
            field_name: name.into(),
        };
        self.add(kind, output_type)
    }

    fn lift(&mut self, producer: NodeId, donor: NodeId, zip_depth: usize, depth: usize) -> NodeId {
        let rest = self.ty(producer).strip(zip_depth).clone();
        let output_type = rest.wrap(&self.context(donor, depth));
        let kind = NodeKind::Lift {
            producer,
            donor,
            zip_depth,
            depth,
        };
        self.add(kind, output_type)
    }

    /// The struct of `fields`, one per row of the first field's first `depth`
    /// axes.
    fn structure(&mut self, fields: &[(&str, NodeId)], depth: usize) -> NodeId {
        let context = fields
            .first()
            .map_or(vec![], |&(_, f)| self.context(f, depth));
        let field_defs = fields.iter().map(|&(name, node)| FieldDef {
            name: name.into(),
            field_type: relative_field_type(&self.ty(node), &context),
        });
        let output_type = NqlType {
            kind: Kind::Struct(StructType {
                fields: field_defs.collect(),
            }),
            optional: false,
        }
        .wrap(&context);
        let fields = fields.iter().map(|&(name, node)| (name.into(), node));
        let kind = NodeKind::Struct {
            fields: fields.collect(),
        };
        self.add(kind, output_type)
    }

    fn projection(&mut self, input: NodeId, value: NodeId, depth: usize) -> NodeId {
        let value_type = self.ty(value);
        let output_type = if self.ty(input).is_optional_at(depth) {
            value_type.optional_at(depth)
        } else {
            value_type
        };
        let kind = NodeKind::Projection {
            input,
            value,
            depth,
        };
        self.add(kind, output_type)
    }

    fn filter(&mut self, input: NodeId, predicate: NodeId) -> NodeId {
        let input_type = self.ty(input);
        let mut cardinality = input_type.cardinality();
        let rows = self.ty(predicate).depth();
        cardinality[rows - 1] = minted(Minted::Rows, cardinality[rows - 1].optional);
        let output_type = input_type.element().clone().wrap(&cardinality);
        self.add(NodeKind::Filter { input, predicate }, output_type)
    }

    /// `group input by key`; `kept` are the input's fields that stay in the
    /// value rows.
    fn group(&mut self, input: NodeId, key: NodeId, kept: &[&str]) -> NodeId {
        let input_type = self.ty(input);
        let mut cardinality = input_type.cardinality();
        let rows = cardinality.pop().expect("a list to group");
        cardinality.push(minted(Minted::Groups, rows.optional));

        // `{key, value}`: the key struct, and the rows' kept fields.
        let fields = input_type.struct_element().fields.iter();
        let kept_fields = fields.filter(|f| kept.contains(&f.name.as_str()));
        let value = NqlType {
            kind: Kind::Struct(StructType {
                fields: kept_fields.cloned().collect(),
            }),
            optional: false,
        }
        .wrap(&[minted(Minted::Value, false)]);
        let mut key_element = self.ty(key).element().clone();
        key_element.optional = false;
        let output_type = struct_of(&[("key", key_element), ("value", value)]).wrap(&cardinality);
        self.add(NodeKind::GroupBy { input, key }, output_type)
    }

    fn flatten(&mut self, input: NodeId, context_depth: usize) -> NodeId {
        let input_type = self.ty(input);
        let mut cardinality = self.context(input, context_depth);
        let list = minted(Minted::Rows, input_type.is_optional_at(context_depth));
        cardinality.push(list);
        let output_type = input_type.element().clone().wrap(&cardinality);
        self.add(NodeKind::Flatten { input }, output_type)
    }

    fn list_literal(&mut self, elements: &[NodeId], depth: usize) -> NodeId {
        let context = self.context(elements[0], depth);
        let relative: Vec<NqlType> = elements
            .iter()
            .map(|&e| relative_field_type(&self.ty(e), &context))
            .collect();
        let relative: Vec<&NqlType> = relative.iter().collect();
        let common = common_type(&relative, Minted::Literal).expect("a common type");
        let output_type = common
            .wrap(&[minted(Minted::Literal, false)])
            .wrap(&context);
        let kind = NodeKind::ListLiteral {
            elements: elements.to_vec(),
            depth,
        };
        self.add(kind, output_type)
    }

    fn coalesce(&mut self, value: NodeId, fallback: NodeId) -> NodeId {
        let value_type = self.ty(value);
        let mut output_type = value_type.present_at(value_type.depth());
        if self.ty(fallback).element().optional {
            output_type = value_type;
        }
        self.add(NodeKind::Coalesce { value, fallback }, output_type)
    }

    fn has_value(&mut self, operand: NodeId, depth: usize) -> NodeId {
        let output_type = bool_type().wrap(&self.context(operand, depth));
        self.add(NodeKind::HasValue { operand }, output_type)
    }

    fn assert_present(&mut self, operand: NodeId, depth: usize) -> NodeId {
        let output_type = self.ty(operand).present_at(depth);
        self.add(NodeKind::AssertPresent { operand, depth }, output_type)
    }

    /// The result without whitespace, or the error message; run in checked
    /// mode, so every node's value is checked against its type.
    fn run(&self, root: NodeId) -> Result<String, String> {
        let types = TestTypes::new();
        let executor = Executor::checked(self.catalog, &types);
        match executor.describe(&self.plan, root) {
            Ok(json) => Ok(compact(&json)),
            Err(error) => Err(error.0),
        }
    }
}

/// `json` without the whitespace outside strings.
fn compact(json: &str) -> String {
    let mut out = String::new();
    let mut in_string = false;
    let mut escaped = false;
    for c in json.chars() {
        if !in_string && c.is_whitespace() {
            continue;
        }
        out.push(c);
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            in_string = !in_string;
        }
    }
    out
}

#[track_caller]
fn ok(b: &B, root: NodeId, expected: &str) {
    assert_eq!(b.run(root), Ok(expected.to_string()));
}

#[track_caller]
fn err(b: &B, root: NodeId, expected: &str) {
    assert_eq!(b.run(root), Err(expected.to_string()));
}

// --- Scans and errors ----------------------------------------------------------

#[test]
fn scans_and_literals() {
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let xs = b.scan("xs");
    let five = b.scan("five");
    let nolist = b.scan("nolist");
    let seven = b.int(7);
    let type_value = b.literal(Scalar::Type(list_type_value(int_type_value(true))));

    ok(&b, xs, "[3,0,2]");
    ok(&b, five, "null");
    ok(&b, nolist, "null");
    ok(&b, seven, "7");
    ok(&b, type_value, "\"list(int?)\"");
}

#[test]
fn only_an_error_the_result_holds_is_raised() {
    // The struct holds the error; the field read from it does not.
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let five = b.scan("five");
    let failing = b.assert_present(five, 0);
    let zero = b.scan("zero");
    let both = b.structure(&[("a", zero), ("b", failing)], 0);
    let picked = b.field(both, "a");

    err(&b, both, "'!' found null");
    ok(&b, picked, "0");
}

// --- Struct, projection, lifts -------------------------------------------------

#[test]
fn a_projection_gives_a_struct_per_row_and_nothing_for_an_empty_one() {
    // courses.{title, n: 1}
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let courses = b.scan("courses");
    let title = b.field(courses, "title");
    let one = b.int(1);
    let ones = b.lift(one, courses, 0, 1);
    let structure = b.structure(&[("title", title), ("n", ones)], 1);
    let root = b.projection(courses, structure, 1);

    ok(
        &b,
        root,
        "[{\"n\":1,\"title\":\"A\"},{\"n\":1,\"title\":\"B\"},{\"n\":1,\"title\":\"C\"}]",
    );
}

#[test]
fn the_empty_struct_is_one_struct() {
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let (kind, output_type) = NodeKind::empty_struct();
    let root = b.add(kind, output_type);

    ok(&b, root, "{}");
}

#[test]
fn a_projection_over_null_rows_gives_null_there() {
    // maybes.{n} and maybes.n
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let maybes = b.scan("maybes");
    let present = b.assert_present(maybes, 1);
    let n = b.field(present, "n");
    let structure = b.structure(&[("n", n)], 1);
    let projected = b.projection(maybes, structure, 1);
    let field = b.field(maybes, "n");

    ok(&b, projected, "[{\"n\":2},null,{\"n\":0},null]");
    ok(&b, field, "[2,null,0,null]");
}

#[test]
fn an_error_in_a_null_row_of_a_projection_is_not_raised() {
    // The value at each row is an error; the projection keeps it only in the
    // rows that are present.
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let five = b.scan("five");
    let failing = b.assert_present(five, 0);
    let nobodies = b.scan("nobodies");
    let lifted = b.lift(failing, nobodies, 0, 1);
    let projected = b.projection(nobodies, lifted, 1);
    let maybes = b.scan("maybes");
    let lifted = b.lift(failing, maybes, 0, 1);
    let with_rows = b.projection(maybes, lifted, 1);

    ok(&b, projected, "[null,null]");
    err(&b, with_rows, "'!' found null");
}

#[test]
fn a_lift_stops_below_the_donors_depth() {
    // rows.zz.(1): the donor has three axes, the lift two.
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let one = b.int(1);
    let rows = b.scan("rows");
    let zz = b.field(rows, "zz");
    let lifted = b.lift(one, zz, 0, 2);
    let root = b.projection(zz, lifted, 2);

    ok(&b, root, "[[1,null,1],null,[],[null,1]]");
}

#[test]
fn a_lift_zips_then_broadcasts() {
    // courses.{t: title, ws: lectures.(title)}
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let courses = b.scan("courses");
    let title = b.field(courses, "title");
    let lectures = b.field(courses, "lectures");
    let per_lecture = b.lift(title, lectures, 1, 2);
    let ws = b.projection(lectures, per_lecture, 2);
    let structure = b.structure(&[("t", title), ("ws", ws)], 1);
    let root = b.projection(courses, structure, 1);

    ok(
        &b,
        root,
        "[{\"t\":\"A\",\"ws\":[\"A\",\"A\"]},{\"t\":\"B\",\"ws\":[]},{\"t\":\"C\",\"ws\":[\"C\"]}]",
    );
}

#[test]
fn a_lift_keeps_the_producers_levels_past_the_zip() {
    // courses.lectures.(courses.title): each lecture gets the whole table.
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let outer = b.scan("courses");
    let courses = b.scan("courses");
    let lectures = b.field(courses, "lectures");
    let lifted = b.lift(outer, lectures, 0, 2);
    let title = b.field(lifted, "title");
    let root = b.projection(lectures, title, 2);

    ok(
        &b,
        root,
        "[[[\"A\",\"B\",\"C\"],[\"A\",\"B\",\"C\"]],[],[[\"A\",\"B\",\"C\"]]]",
    );
}

#[test]
fn list_literals_hold_each_rows_values_nulls_and_lists_included() {
    // [rows.a, rows.a] and rows.(flatten([zz, zz]))
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let rows = b.scan("rows");
    let a = b.field(rows, "a");
    let twice = b.list_literal(&[a, a], 0);
    let zz = b.field(rows, "zz");
    let both = b.list_literal(&[zz, zz], 1);
    let flat = b.flatten(both, 1);
    let projected = b.projection(rows, flat, 1);

    ok(&b, twice, "[[1,null,0,7],[1,null,0,7]]");
    ok(&b, projected, "[[1,2,3,1,2,3],[],[],[]]");
}

// --- Optional values in lists --------------------------------------------------

#[test]
fn coalesce_has_value_and_assert_present_work_per_row() {
    // rows.(a ?? 0), rows.(has_value(a)), rows.(a!), rows.(ys.(v ?? k)),
    // rows.(ys.(has_value(v))), rows.(ys.(v!))
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let rows = b.scan("rows");
    let a = b.field(rows, "a");
    let zero = b.int(0);
    let zeros = b.lift(zero, rows, 0, 1);
    let coalesced = b.coalesce(a, zeros);
    let has = b.has_value(a, 1);
    let present = b.assert_present(a, 1);
    let ys = b.field(rows, "ys");
    let v = b.field(ys, "v");
    let k = b.field(ys, "k");
    let v_or_k = b.coalesce(v, k);
    let has_v = b.has_value(v, 2);
    let v_present = b.assert_present(v, 2);

    ok(&b, coalesced, "[1,0,0,7]");
    ok(&b, has, "[true,false,true,true]");
    err(&b, present, "'!' found null");
    ok(&b, v_or_k, "[[5,2,1],null,[],[1]]");
    ok(&b, has_v, "[[true,false,false],null,[],[true]]");
    err(&b, v_present, "'!' found null");
}

#[test]
fn has_value_and_assert_present_test_the_outermost_optional_list() {
    // rows.(has_value(xs)), rows.(has_value(zz)), rows.(xs!)
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let rows = b.scan("rows");
    let xs = b.field(rows, "xs");
    let has_xs = b.has_value(xs, 1);
    let zz = b.field(rows, "zz");
    let has_zz = b.has_value(zz, 1);
    let present = b.assert_present(xs, 1);

    ok(&b, has_xs, "[true,false,true,true]");
    ok(&b, has_zz, "[true,false,true,true]");
    err(&b, present, "'!' found null");
}

// --- Filter, flatten, group ----------------------------------------------------

#[test]
fn a_filter_keeps_each_rows_elements_and_null_lists() {
    // rows.(ys[has_value(v)])
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let rows = b.scan("rows");
    let ys = b.field(rows, "ys");
    let v = b.field(ys, "v");
    let has_v = b.has_value(v, 2);
    let filtered = b.filter(ys, has_v);
    let root = b.projection(rows, filtered, 1);

    ok(
        &b,
        root,
        "[[{\"k\":1,\"v\":5}],null,[],[{\"k\":3,\"v\":1}]]",
    );
}

#[test]
fn flatten_skips_null_and_empty_lists_in_each_row() {
    // rows.(flatten(zz)) and flatten(rows.zz)
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let rows = b.scan("rows");
    let zz = b.field(rows, "zz");
    let per_row = b.flatten(zz, 1);
    let all = b.flatten(zz, 0);

    ok(&b, per_row, "[[1,2,3],null,[],[]]");
    ok(&b, all, "[1,2,3]");
}

#[test]
fn group_compares_optional_keys_and_keeps_first_seen_order() {
    // group(rows, by: {a}), its keys, and rows.(group(ys, by: {v}))
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let rows = b.scan("rows");
    let a = b.field(rows, "a");
    let key = b.structure(&[("a", a)], 1);
    let groups = b.group(rows, key, &["xs"]);
    let ys = b.field(rows, "ys");
    let v = b.field(ys, "v");
    let inner_key = b.structure(&[("v", v)], 2);
    let inner = b.group(ys, inner_key, &["k"]);

    ok(
        &b,
        groups,
        "[{\"key\":{\"a\":1},\"value\":[{\"xs\":[1,2,3]}]},\
         {\"key\":{\"a\":null},\"value\":[{\"xs\":null}]},\
         {\"key\":{\"a\":0},\"value\":[{\"xs\":[]}]},\
         {\"key\":{\"a\":7},\"value\":[{\"xs\":[4]}]}]",
    );
    ok(
        &b,
        inner,
        "[[{\"key\":{\"v\":5},\"value\":[{\"k\":1}]},\
         {\"key\":{\"v\":null},\"value\":[{\"k\":2},{\"k\":1}]}],null,[],\
         [{\"key\":{\"v\":1},\"value\":[{\"k\":3}]}]]",
    );
}

#[test]
fn group_on_types_as_keys() {
    // group(types, by: {t})
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let types = b.scan("types");
    let t = b.field(types, "t");
    let key = b.structure(&[("t", t)], 1);
    let root = b.group(types, key, &["n"]);

    ok(
        &b,
        root,
        "[{\"key\":{\"t\":\"int\"},\"value\":[{\"n\":1},{\"n\":4}]},\
         {\"key\":{\"t\":\"int?\"},\"value\":[{\"n\":2}]},\
         {\"key\":{\"t\":\"list(int)\"},\"value\":[{\"n\":3}]},\
         {\"key\":{\"t\":\"list(int?)\"},\"value\":[{\"n\":5}]}]",
    );
}

#[test]
fn both_zeros_and_every_nan_are_one_group_each() {
    // group(fs, by: {x}); Python keeps the two NaNs apart (it compares them by
    // object), where here they are one group.
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let fs = b.scan("fs");
    let x = b.field(fs, "x");
    let key = b.structure(&[("x", x)], 1);
    let root = b.group(fs, key, &["n"]);

    ok(
        &b,
        root,
        "[{\"key\":{\"x\":-0.0},\"value\":[{\"n\":0},{\"n\":3}]},\
         {\"key\":{\"x\":1.5},\"value\":[{\"n\":1}]},\
         {\"key\":{\"x\":NaN},\"value\":[{\"n\":2},{\"n\":4}]}]",
    );
}

#[test]
fn a_group_key_with_an_error_makes_the_groups_that_error() {
    let catalog = catalog();
    let mut b = B::new(&catalog);
    let rows = b.scan("rows");
    let a = b.field(rows, "a");
    let present = b.assert_present(a, 1);
    let key = b.structure(&[("a", present)], 1);
    let root = b.group(rows, key, &["xs"]);

    err(&b, root, "'!' found null");
}

// --- The result as text -----------------------------------------------------------

#[test]
fn the_text_is_pythons_indented_json() {
    // python3: json.dumps(value, indent=2, sort_keys=True)
    let row = struct_of(&[
        ("b", float_type()),
        ("B", lists(int_type(), &[&axis("B")])),
        ("é", text_type()),
        ("a_", optional(int_type())),
        ("a", struct_of(&[])),
    ]);
    let rows = lists(row, &[&axis("rows")]);
    let value = list(vec![strukt(vec![
        float(1e16),
        ints(&[1, 2]),
        text("é☃😀\"\\\n\u{7f}/\u{1}"),
        null(),
        strukt(vec![]),
    ])]);

    let expected = "[\n  {\n    \"B\": [\n      1,\n      2\n    ],\n    \"a\": {},\n    \
                    \"a_\": null,\n    \"b\": 1e+16,\n    \
                    \"\\u00e9\": \"\\u00e9\\u2603\\ud83d\\ude00\\\"\\\\\\n\\u007f/\\u0001\"\n  }\n]";
    assert_eq!(format_result_json(&value, &rows), expected);
}

#[test]
fn non_finite_floats_and_empty_lists() {
    let floats = lists(float_type(), &[&axis("fs")]);
    let value = list(vec![
        float(f64::INFINITY),
        float(f64::NEG_INFINITY),
        float(f64::NAN),
        float(1.5e-7),
    ]);

    assert_eq!(
        format_result_json(&value, &floats),
        "[\n  Infinity,\n  -Infinity,\n  NaN,\n  1.5e-07\n]"
    );
    assert_eq!(format_result_json(&list(vec![]), &floats), "[]");
}
