/**
 * scripts/corpusCatalogs.mjs: the text of each member of a JSON object, as is.
 *
 * Run with `npm test`.
 */

import assert from "node:assert/strict";
import { test } from "node:test";

import { rawMembers } from "../scripts/corpusCatalogs.mjs";

test("each member's value is its own text, whatever its kind, the last one included", () => {
  const values = ['"a, }"', "9007199254740993", "-1.5e3", "true", "false", "null", "{}", '{"b": [1, "}"]}', "[]"];
  for (const value of values) {
    for (const text of [`{"x": ${value}}`, `{"x": ${value}, "y": 1}`, `{"w": 1, "x": ${value}\n}`]) {
      assert.equal(rawMembers(text).get("x"), value, text);
    }
  }
  assert.deepEqual([...rawMembers("{}")], []);
});
