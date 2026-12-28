/**
 * NQL ints are arbitrary-precision. Runs queries through the playground's own
 * Pyodide bridge, where an int with |n| >= 2^53 arrives as a `bigint`, and checks that resultJson writes every one with its exact digits,
 * wherever it sits in the result.
 *
 * Run with `npm test` (Node 22.18+, for .ts imports).
 */

import assert from "node:assert/strict";
import { before, test } from "node:test";

import { compilerBridge, nullForNone, runQueryIn } from "../lib/nqlCompilerClient.ts";
import { resultJson } from "../lib/resultJson.ts";
import { loadWithBridge } from "../scripts/nqlNode.mjs";

let pyodide;
before(async () => {
  pyodide = await loadWithBridge(compilerBridge);
});

function resultOf(query) {
  const outcome = runQueryIn(pyodide, query);
  assert.equal(outcome.ok, true, JSON.stringify(outcome.error));
  return outcome.result;
}

const cases = [
  ["9007199254740993", "9007199254740993"],
  [
    "{big: 9007199254740993, neg: -9007199254740993, first_bigint: 9007199254740992, last_number: 9007199254740991}",
    '{"big":9007199254740993,"neg":-9007199254740993,"first_bigint":9007199254740992,"last_number":9007199254740991}',
  ],
  ["customers->{x: id * 9007199254740993}->x", "[9007199254740993,18014398509481986,27021597764222979]"],
  [
    "customers->[orders->{big: 9007199254740993}]",
    '[[{"big":9007199254740993},{"big":9007199254740993}],[{"big":9007199254740993}],[{"big":9007199254740993}]]',
  ],
  ["group(customers, by: {k: 9007199254740993})->{k, n: count(value)}", '[{"k":9007199254740993,"n":3}]'],
];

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
  const result = resultOf('customers->{name, id, score: id / 2, vip: id = 1, orders: orders->{id}}');
  assert.equal(resultJson(result), JSON.stringify(result));
  assert.equal(resultJson(result, 2), JSON.stringify(result, null, 2));
});

test("None is written as null", () => {
  assert.equal(resultJson({ a: undefined, b: [undefined, 1] }), '{"a":null,"b":[null,1]}');
});

test("every None in a run's result arrives as null", () => {
  const proxy = pyodide.runPython("{'a': None, 'b': [None, [1, None]], 'c': {'d': None}}");
  const converted = proxy.toJs({ dict_converter: Object.fromEntries });
  proxy.destroy();
  assert.deepEqual(converted.a, undefined);
  assert.deepEqual(nullForNone(converted), { a: null, b: [null, [1, null]], c: { d: null } });
});
