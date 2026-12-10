/**
 * Checks the result grid's layout: for each shape and view, the cells tile
 * the grid exactly (no gaps, no overlaps), long nested lists collapse, and
 * hidden, folded and pinned columns are laid out as the view says.
 *
 * Run with `npm test` (Node 22.18+, for .ts imports).
 */

import assert from "node:assert/strict";
import { test } from "node:test";

import { columnOf, emptyView, fitsType, hiddenLeafCount, layoutGrid, viewFor, viewKey, visibleFields } from "../lib/resultLayout.ts";

const leaf = (name, type, levels = 0) => ({
  name,
  type,
  optional: false,
  axes: Array.from({ length: levels }, (_, i) => ({ alignment: `A${i}`, optional: false })),
});
const struct = (name, fields, levels = 0) => ({ ...leaf(name, "struct", levels), fields });

const ITEM = struct("items", [leaf("name", "text"), leaf("price", "float")], 1);
const CUSTOMERS = struct(
  "",
  [
    leaf("name", "text"),
    struct("address", [leaf("city", "text"), leaf("zip", "text")]),
    struct("orders", [leaf("status", "text"), ITEM, leaf("tags", "text", 1)], 1),
  ],
  1,
);

const items = (n) => Array.from({ length: n }, (_, i) => ({ name: `i${i}`, price: i }));
const CUSTOMER_ROWS = [
  {
    name: "Alice",
    address: { city: "A", zip: "1" },
    orders: [
      { status: "s", items: items(12), tags: ["a", "b", "c", "d", "e"] },
      { status: "p", items: items(1), tags: [] },
    ],
  },
  { name: "Bob", address: { city: "B", zip: "2" }, orders: [] },
  { name: "Carol", address: { city: "C", zip: "3" }, orders: [{ status: "d", items: [], tags: ["x"] }] },
];

function view(changes = {}) {
  const v = emptyView();
  for (const [key, items] of Object.entries(changes)) v[key] = new Set(items);
  return v;
}

function layout(type, value, v = emptyView()) {
  const col = columnOf(type, type.name, "", v, true);
  assert.equal(col?.kind, "list");
  return layoutGrid(value, col, v);
}

/** Every grid position is covered by exactly one cell; keys are unique. */
function assertTiles({ columns, cells }) {
  const rows = Math.max(...cells.map((cell) => cell.row + cell.rowSpan));
  const seen = new Map();
  for (const cell of cells) {
    assert.ok(cell.rowSpan >= 1 && cell.colSpan >= 1, `empty span: ${cell.key}`);
    for (let r = cell.row; r < cell.row + cell.rowSpan; r++) {
      for (let c = cell.col; c < cell.col + cell.colSpan; c++) {
        assert.ok(c < columns, `${cell.key} past the last column`);
        const at = `${r},${c}`;
        assert.ok(!seen.has(at), `${cell.key} overlaps ${seen.get(at)} at ${at}`);
        seen.set(at, cell.key);
      }
    }
  }
  assert.equal(seen.size, rows * columns, "gaps in the grid");
  assert.equal(new Set(cells.map((cell) => cell.key)).size, cells.length, "duplicate keys");
}

const values = (grid) => grid.cells.filter((cell) => cell.content.kind === "value").map((cell) => cell.content.value);
const more = (grid) => grid.cells.filter((cell) => cell.content.kind === "more").map((cell) => cell.content);

const VIEWS = {
  default: view(),
  expanded: view({ expanded: ["orders.items@/0/0", "orders.tags@/0/0"] }),
  "hidden leaf": view({ hidden: ["orders.status", "address.zip"] }),
  "hidden group": view({ hidden: ["orders"] }),
  "all fields of a group hidden": view({ hidden: ["orders.items.name", "orders.items.price"] }),
  "folded list": view({ folded: ["orders.items"] }),
  "folded struct": view({ folded: ["address"] }),
  "folded list of scalars": view({ folded: ["orders.tags"] }),
  pinned: view({ pinned: ["orders", "name"] }),
  "pinned nested column": view({ pinned: ["orders.items.price", "address.city"] }),
};

for (const [name, v] of Object.entries(VIEWS)) {
  test(`tiles the grid: ${name}`, () => assertTiles(layout(CUSTOMERS, CUSTOMER_ROWS, v)));
}

test("a long nested list shows its first 3 elements and a control", () => {
  const grid = layout(CUSTOMERS, CUSTOMER_ROWS);
  assert.deepEqual(
    more(grid).map(({ list, more, open }) => [list, more, open]),
    [
      ["orders.items@/0/0", 9, false],
      ["orders.tags@/0/0", 2, false],
    ],
  );
  assert.ok(!values(grid).includes("i3"));
  assert.ok(!values(grid).includes("e"));
});

test("an expanded list shows every element, then the control to collapse it", () => {
  const grid = layout(CUSTOMERS, CUSTOMER_ROWS, VIEWS.expanded);
  assert.ok(values(grid).includes("i11"));
  assert.deepEqual(
    more(grid).map(({ open }) => open),
    [true, true],
  );
});

test("a list one longer than the limit is shown whole", () => {
  const rows = [{ ...CUSTOMER_ROWS[0], orders: [{ status: "s", items: items(4), tags: [] }] }];
  const grid = layout(CUSTOMERS, rows);
  assert.deepEqual(more(grid), []);
  assert.ok(values(grid).includes("i3"));
});

test("the outermost list never collapses", () => {
  const rows = Array.from({ length: 8 }, (_, i) => ({ ...CUSTOMER_ROWS[1], name: `c${i}` }));
  const grid = layout(CUSTOMERS, rows);
  assert.deepEqual(more(grid), []);
  assert.ok(values(grid).includes("c7"));
});

test("a group whose fields are all hidden is hidden", () => {
  const grid = layout(CUSTOMERS, CUSTOMER_ROWS, VIEWS["all fields of a group hidden"]);
  const heads = grid.cells.filter((cell) => cell.content.kind === "head").map((cell) => cell.content.path);
  assert.ok(!heads.includes("orders.items"));
  assert.ok(heads.includes("orders.tags"));
});

test("all columns hidden leaves no grid", () => {
  const v = view({ hidden: ["name", "address", "orders"] });
  assert.equal(columnOf(CUSTOMERS, "", "", v, true), null);
});

test("a folded column has one summary cell per row and adds no header rows", () => {
  const grid = layout(CUSTOMERS, CUSTOMER_ROWS, view({ folded: ["orders"] }));
  const summaries = grid.cells.filter((cell) => cell.content.kind === "summary");
  assert.equal(summaries.length, 3);
  assert.equal(grid.headerRows, 2); // address over city and zip
});

test("pinned columns stay in place", () => {
  const grid = layout(CUSTOMERS, CUSTOMER_ROWS, VIEWS.pinned);
  const top = grid.cells.filter((cell) => cell.content.kind === "head" && cell.row === 0);
  assert.deepEqual(
    top.map((cell) => cell.content.path),
    ["name", "address", "orders"],
  );
  // name | city zip | status, items.name, items.price, tags
  assert.deepEqual(grid.pinned, [true, false, false, true, true, true, true]);
});

test("a cell across a pinned edge is split there, keeping its content in the first piece", () => {
  const grid = layout(CUSTOMERS, CUSTOMER_ROWS, VIEWS["pinned nested column"]);
  assert.deepEqual(grid.pinned, [false, true, false, false, false, true, false]);
  for (const cell of grid.cells) {
    const span = grid.pinned.slice(cell.col, cell.col + cell.colSpan);
    assert.ok(span.every((p) => p === span[0]), `${cell.key} crosses a pinned edge`);
  }
  const pieces = grid.cells.filter((cell) => cell.key.startsWith("orders:head"));
  assert.deepEqual(
    pieces.map((cell) => [cell.key, cell.col, cell.colSpan, cell.content.kind, cell.joined ?? false, cell.whenStuck ?? false]),
    [
      ["orders:head", 3, 2, "head", true, false],
      // The pinned piece repeats the label, for when the first piece has scrolled away.
      ["orders:head:5", 5, 1, "head", true, true],
      ["orders:head:6", 6, 1, "blank", false, false],
    ],
  );
});

test("a list of lists numbers each outer level, collapses inner levels, and tiles", () => {
  const type = struct("", [leaf("a", "int"), leaf("b", "int")], 3);
  const value = [
    [
      [{ a: 1, b: 2 }],
      Array.from({ length: 6 }, (_, i) => ({ a: i, b: i })),
    ],
    [],
    [[]],
  ];
  const grid = layout(type, value, view({ pinned: ["a"] }));
  assertTiles(grid);
  assert.equal(grid.columns, 4);
  const numbers = grid.cells.filter((cell) => cell.content.kind === "number");
  assert.deepEqual(
    numbers.map((cell) => [cell.col, cell.content.n]),
    [
      [1, 1],
      [1, 2],
      [0, 1],
      [0, 2],
      [1, 1],
      [0, 3],
    ],
  );
  assert.deepEqual(grid.pinned, [false, false, true, false]);
  assert.deepEqual(
    more(grid).map(({ list, more }) => [list, more]),
    [["@/0/1", 3]],
  );
});

test("large ints pass through as values", () => {
  const grid = layout(struct("", [leaf("n", "int", 1)], 1), [{ n: [9007199254740993n, 1n, 2n, 3n, 4n] }]);
  assertTiles(grid);
  assert.ok(values(grid).includes(9007199254740993n));
});

test("lists of scalars and of empty structs tile", () => {
  assertTiles(layout(leaf("", "int", 2), [[1, 2, 3, 4, 5, 6], [], [7]]));
  assertTiles(layout(struct("", [], 1), [{}, {}]));
});

test("nulls fit optional types and tile as one null cell", () => {
  const optional = (node, element, ...axes) => ({
    ...node,
    optional: element,
    axes: node.axes.map((axis, i) => ({ ...axis, optional: axes[i] ?? false })),
  });
  // `people: list({name, address: {city}?, scores: list(int)?})` with a null address and scores.
  const people = struct(
    "",
    [leaf("name", "text"), optional(struct("address", [leaf("city", "text")]), true), optional(leaf("scores", "int", 1), false, true)],
    1,
  );
  const rows = [
    { name: "Ada", address: { city: "London" }, scores: [3, 4] },
    { name: "Bo", address: null, scores: null },
  ];
  assert.ok(fitsType(rows, people));
  assert.ok(!fitsType([{ name: null, address: null, scores: null }], people));
  const grid = layout(people, rows);
  assertTiles(grid);
  assert.deepEqual(values(grid), ["Ada", "London", 3, 4, "Bo", null, null]);
  // A list of optional lists, and a list of optional elements.
  const nested = optional(leaf("", "int", 2), false, false, true);
  assert.ok(fitsType([[1], null, []], nested));
  assertTiles(layout(nested, [[1], null, []]));
  const marks = optional(leaf("", "int", 1), true);
  assert.ok(fitsType([6, null, 8], marks));
  // Only `null` is null: the compiler hands over `null`; Pyodide's `undefined` is turned into it.
  assert.ok(!fitsType([6, undefined, 8], marks));
  assertTiles(layout(marks, [6, null, 8]));
  const optionalRows = optional(struct("", [leaf("f", "int")], 1), true);
  assertTiles(layout(optionalRows, [{ f: 5 }, null]));
  assert.deepEqual(values(layout(optionalRows, [{ f: 5 }, null])), [5, null]);
});

test("the view key ignores alignment names", () => {
  const renamed = { ...CUSTOMERS, axes: [{ alignment: "Z", optional: false }] };
  assert.equal(viewKey(renamed), viewKey(CUSTOMERS));
  assert.notEqual(viewKey(struct("", [leaf("name", "text")], 2)), viewKey(struct("", [leaf("name", "text")], 1)));
});

test("cell keys stay the same when lists expand and columns pin", () => {
  const keys = (v) => new Map(layout(CUSTOMERS, CUSTOMER_ROWS, v).cells.map((cell) => [cell.key, cell.content.kind]));
  const collapsed = keys(VIEWS.default);
  for (const other of [keys(VIEWS.expanded), keys(VIEWS.pinned)]) {
    for (const [key, kind] of collapsed) assert.equal(other.get(key), kind, key);
  }
});

test("a top-level struct shows only fields with a visible column", () => {
  const type = struct("", [struct("a", [leaf("x", "int"), leaf("y", "int")]), leaf("b", "int")]);
  const names = (v) => visibleFields(type, "", v).map((field) => field.name);
  assert.deepEqual(names(view()), ["a", "b"]);
  assert.deepEqual(names(view({ hidden: ["a.x"] })), ["a", "b"]);
  assert.deepEqual(names(view({ hidden: ["a.x", "a.y"] })), ["b"]);
});

test("a view carries over to results of the same shape, without expanded lists", () => {
  const first = { result: 1 };
  const v = view({ hidden: ["name"], expanded: ["orders.items@/0/0"] });
  const saved = { shape: "S", result: first, view: v };
  assert.equal(viewFor(saved, "S", first), v);
  const rerun = viewFor(saved, "S", { result: 1 });
  assert.deepEqual([...rerun.hidden], ["name"]);
  assert.equal(rerun.expanded.size, 0);
  assert.equal(viewFor(saved, "T", first).hidden.size, 0);
  assert.equal(viewFor(null, "S", first).hidden.size, 0);
});

test("the hidden count counts leaf columns, also those under a hidden column", () => {
  const view = emptyView();
  assert.equal(hiddenLeafCount(CUSTOMERS, view), 0);
  view.hidden.add("orders.status");
  assert.equal(hiddenLeafCount(CUSTOMERS, view), 1);
  // orders has status, items.name, items.price and tags; status is not counted twice.
  view.hidden.add("orders");
  assert.equal(hiddenLeafCount(CUSTOMERS, view), 4);
  view.hidden.add("name");
  assert.equal(hiddenLeafCount(CUSTOMERS, view), 5);
  // An empty struct is one column, shown as `{}`.
  const withEmpty = struct("", [leaf("name", "text"), struct("meta", [])], 1);
  assert.equal(hiddenLeafCount(withEmpty, { ...emptyView(), hidden: new Set(["meta"]) }), 1);
});
