/**
 * Checks the check while typing through the playground's own Pyodide bridge:
 * a query's parse or annotation error as a run reports it, or its hover types.
 *
 * Run with `npm test` (Node 22.18+, for .ts imports).
 */

import assert from "node:assert/strict";
import { before, test } from "node:test";

import { checkQueryIn, compilerBridge, runQueryIn } from "../lib/nqlCompilerClient.ts";
import { loadWithBridge } from "../scripts/nqlNode.mjs";

let pyodide;
before(async () => {
  pyodide = await loadWithBridge(compilerBridge);
});

test("a query that type-checks has types and no error", () => {
  const check = checkQueryIn(pyodide, "customers.{id}");
  assert.equal(check.error, null);
  assert.ok(check.spans && check.spans.length > 0);
  assert.equal(check.spans[0].type_tree.alignments.length, 1);
});

for (const [query, kind] of [["{x: 1", "parse"], ["{x: 1}.{a: y}", "annotation"]]) {
  test(`a ${kind} error is the error a run reports, without types`, () => {
    const check = checkQueryIn(pyodide, query);
    assert.equal(check.spans, null);
    assert.equal(check.error?.kind, kind);
    assert.deepEqual(check.error, runQueryIn(pyodide, query).error);
  });
}
