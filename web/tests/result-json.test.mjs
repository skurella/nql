/**
 * NQL ints are 64-bit. Runs queries through the playground's interface, on the
 * Rust compiler the playground runs and on the Python implementation, where an
 * int with |n| >= 2^53 arrives as a `bigint`, and checks that resultJson writes
 * every one with its exact digits, wherever it sits in the result.
 *
 * Run with `npm test` (Node 22.18+, for .ts imports).
 */

import assert from "node:assert/strict";
import { describe, test } from "node:test";

import { resultJson } from "../lib/resultJson.ts";
import { loadPyodideBridge, nullForNone } from "./support/pyodideBridge.mjs";
import { loadWasmBridge } from "./support/wasmBridge.mjs";

const wasm = await loadWasmBridge();
const pyodide = await loadPyodideBridge();

const cases = [
  ["9007199254740993", "9007199254740993"],
  [
    "{big: 9007199254740993, neg: -9007199254740993, first_bigint: 9007199254740992, last_number: 9007199254740991}",
    '{"big":9007199254740993,"neg":-9007199254740993,"first_bigint":9007199254740992,"last_number":9007199254740991}',
  ],
  ["customers.{x: id * 9007199254740993}.x", "[9007199254740993,18014398509481986,27021597764222979]"],
  [
    "customers.orders.{big: 9007199254740993}",
    '[[{"big":9007199254740993},{"big":9007199254740993}],[{"big":9007199254740993}],[{"big":9007199254740993}]]',
  ],
  ["group(customers, by: {k: 9007199254740993}).{k, n: count(value)}", '[{"k":9007199254740993,"n":3}]'],
];

for (const bridge of [wasm, pyodide]) {
  describe(bridge.name, () => {
    function resultOf(query) {
      const outcome = bridge.run("sample", query);
      assert.equal(outcome.ok, true, JSON.stringify(outcome.error));
      return outcome.result;
    }

    for (const [query, expected] of cases) {
      test(`exact ints in ${JSON.stringify(query)}`, () => {
        assert.equal(resultJson(resultOf(query)), expected);
      });
    }

    test("ints from 2^53 up arrive as bigints, smaller ones as numbers", () => {
      assert.equal(resultOf("9007199254740993"), 9007199254740993n);
      assert.equal(resultOf("9007199254740992"), 9007199254740992n);
      assert.equal(resultOf("-9007199254740992"), -9007199254740992n);
      assert.equal(resultOf("9007199254740991"), 9007199254740991);
    });

    test("without bigints, resultJson matches JSON.stringify", () => {
      const result = resultOf('customers.{name, id, score: id / 2, vip: id = 1, orders: orders.{id}}');
      assert.equal(resultJson(result), JSON.stringify(result));
      assert.equal(resultJson(result, 2), JSON.stringify(result, null, 2));
    });

    test("every null in a run's result arrives as null", () => {
      const result = resultOf("customers.{name, phone}");
      assert.ok(result.some((row) => row.phone === null), "the sample has a customer without a phone");
      assert.ok(result.every((row) => row.phone !== undefined));
    });
  });
}

test("None is written as null", () => {
  assert.equal(resultJson({ a: undefined, b: [undefined, 1] }), '{"a":null,"b":[null,1]}');
});

test("every None Pyodide hands over is null in a run's result", () => {
  const proxy = pyodide.pyodide.runPython("{'a': None, 'b': [None, [1, None]], 'c': {'d': None}}");
  const converted = proxy.toJs({ dict_converter: Object.fromEntries });
  proxy.destroy();
  assert.deepEqual(converted.a, undefined);
  assert.deepEqual(nullForNone(converted), { a: null, b: [null, [1, null]], c: { d: null } });
});
