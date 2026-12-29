/**
 * Checks the check while typing through the playground's interface, on the
 * Rust compiler the playground runs and on the Python implementation: a
 * query's parse or annotation error as a run reports it, or its hover types.
 *
 * Run with `npm test` (Node 22.18+, for .ts imports).
 */

import assert from "node:assert/strict";
import { describe, test } from "node:test";

import { loadPyodideBridge } from "./support/pyodideBridge.mjs";
import { loadWasmBridge } from "./support/wasmBridge.mjs";

const bridges = [await loadWasmBridge(), await loadPyodideBridge()];

for (const bridge of bridges) {
  describe(bridge.name, () => {
    test("a query that type-checks has types and no error", () => {
      const check = bridge.check("sample", "customers.{id}");
      assert.equal(check.error, null);
      assert.ok(check.spans && check.spans.length > 0);
      assert.equal(check.spans[0].type_tree.axes.length, 1);
    });

    for (const [query, kind] of [["{x: 1", "parse"], ["{x: 1}.{a: y}", "annotation"]]) {
      test(`a ${kind} error is the error a run reports, without types`, () => {
        const check = bridge.check("sample", query);
        assert.equal(check.spans, null);
        assert.equal(check.error?.kind, kind);
        assert.deepEqual(check.error, bridge.run("sample", query).error);
      });
    }
  });
}
