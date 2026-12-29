/**
 * Checks the hover lookup: which typed span is innermost at a position, and
 * the stretch of its own text between its children.
 *
 * Run with `npm test` (Node 22.18+, for .ts imports).
 */

import assert from "node:assert/strict";
import { test } from "node:test";

import { typeAt, utf16ToCodePoint } from "../lib/typeSpans.ts";

// `students->{n: cohort + 1}`, in the compiler's pre-order.
const query = "students->{n: cohort + 1}";
const spans = [
  { start: 0, end: 25, name: "projection" },
  { start: 0, end: 8, name: "students" },
  { start: 14, end: 24, name: "cohort + 1" },
  { start: 14, end: 20, name: "cohort" },
  { start: 23, end: 24, name: "1" },
];

function at(index) {
  const found = typeAt(spans, index);
  return found && { name: found.node.name, text: query.slice(found.from, found.to) };
}

test("a leaf is innermost over its own text", () => {
  assert.deepEqual(at(2), { name: "students", text: "students" });
  assert.deepEqual(at(14), { name: "cohort", text: "cohort" });
});

test("a parent is innermost only between its children", () => {
  assert.deepEqual(at(21), { name: "cohort + 1", text: " + " });
  assert.deepEqual(at(8), { name: "projection", text: "->{n: " });
  assert.deepEqual(at(24), { name: "projection", text: "}" });
});

test("a position outside every span has no type", () => {
  assert.equal(typeAt(spans, 25), null);
  assert.equal(typeAt([], 0), null);
});

test("equal spans resolve to the later, deeper one", () => {
  const same = [{ start: 0, end: 3, name: "outer" }, { start: 0, end: 3, name: "inner" }];
  assert.equal(typeAt(same, 1).node.name, "inner");
});

test("positions after astral characters count code points", () => {
  const text = 'f("😀", x)';
  assert.equal(utf16ToCodePoint(text, 3), 3);
  assert.equal(utf16ToCodePoint(text, 5), 4);
  assert.equal(utf16ToCodePoint(text, text.indexOf("x")), [...'f("😀", '].length);
  assert.equal(utf16ToCodePoint("\udc00a", 2), 2);
});
