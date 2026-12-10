/**
 * The Rust compiler as the playground loads it (lib/nqlWasmRuntime.ts over the
 * staged wasm): the shape of what it returns, that a trap is recovered from,
 * and that a query at the parser's depth limit, for each recursive construct,
 * runs in the wasm's own stack.
 *
 * Run with `npm test` (Node 22.18+, for .ts imports).
 */

import assert from "node:assert/strict";
import { test } from "node:test";

import { sampleCatalogJson } from "../lib/.generated/nqlWasm.ts";
import { loadCompiler, nodeLoader } from "../scripts/nqlNode.mjs";
import { WasmCompiler } from "../lib/nqlWasmRuntime.ts";

const compiler = await loadCompiler(sampleCatalogJson);

test("a run has the keys the Python bridge's run_nql had, in its order", () => {
  const run = compiler.runQuery("customers.{name, id}");
  assert.deepEqual(Object.keys(run), ["ok", "result", "plan", "plan_graph", "result_type"]);
  assert.deepEqual(Object.keys(run.plan_graph), ["root", "nodes", "edges"]);
  assert.deepEqual(Object.keys(run.plan_graph.nodes[0]), ["id", "kind", "detail", "type", "alignments", "type_tree", "span"]);
  assert.deepEqual(Object.keys(run.result_type), ["name", "type", "optional", "axes", "fields"]);
});

test("errors have a kind, message, span and snippet; an execution error has no span", () => {
  assert.deepEqual(compiler.runQuery("{x: 1"), {
    ok: false,
    error: {
      kind: "parse",
      message: "unexpected end of input at line 1, column 6",
      span: { start: 5, end: 5 },
      snippet: "1 | {x: 1\n  |      ^ (empty span)",
    },
  });
  assert.deepEqual(compiler.runQuery("1 // 0"), {
    ok: false,
    error: { kind: "execution", message: "division by zero", span: null, snippet: null },
  });
  assert.deepEqual(compiler.checkQuery("{x: 1").spans, null);
  assert.deepEqual(Object.keys(compiler.checkQuery("customers.{id}")), ["error", "spans"]);
});

test("a struct field named __proto__ is a field", () => {
  const { result } = compiler.runQuery("{__proto__: 1, a: 2}");
  assert.deepEqual(Object.keys(result), ["__proto__", "a"]);
  assert.equal(Object.getPrototypeOf(result), Object.prototype);
});

test("a panic is recovered from: the next query runs", async () => {
  const fresh = await WasmCompiler.create(nodeLoader, sampleCatalogJson);
  const glueBefore = fresh.currentGlue;
  // A session whose calls panic in Rust, as a bug in the compiler would.
  const real = fresh.session;
  fresh.session = {
    run: () => glueBefore.panic_for_test(),
    check: () => glueBefore.panic_for_test(),
    schema: () => real.schema(),
  };
  const originalError = console.error;
  console.error = () => {};
  try {
    assert.throws(() => fresh.runQuery("1 + 1"), WebAssembly.RuntimeError);
    assert.equal(fresh.isBroken, true);
    // The check while typing finds nothing; a run throws while it rebuilds.
    assert.deepEqual(fresh.checkQuery("1"), { error: null, spans: null });
    assert.throws(() => fresh.runQuery("1 + 1"), /restarting/);
    await fresh.ready();
  } finally {
    console.error = originalError;
  }
  assert.equal(fresh.isBroken, false);
  assert.notEqual(fresh.currentGlue, glueBefore, "a fresh glue instance");
  assert.equal(fresh.runQuery("1 + 1").result, 2);
  assert.equal(fresh.checkQuery("customers.{id}").error, null);
});

test("a RangeError from the engine's stack is handled as a trap", async () => {
  const fresh = await WasmCompiler.create(nodeLoader, sampleCatalogJson);
  const real = fresh.session;
  fresh.session = { ...real, run: () => { throw new RangeError("Maximum call stack size exceeded"); }, check: real.check.bind(real) };
  const originalError = console.error;
  console.error = () => {};
  try {
    assert.throws(() => fresh.runQuery("1"), RangeError);
    await fresh.ready();
  } finally {
    console.error = originalError;
  }
  assert.equal(fresh.runQuery("1 + 1").result, 2);
});

/** The constructs that recurse, as in rust/crates/nql/src/plan/builder_tests.rs. */
const constructs = {
  struct: (n) => `${"{a: ".repeat(n)}1${"}".repeat(n)}`,
  dot: (n) => `customers${".(it)".repeat(n)}`,
  bracket: (n) => `customers${"[true]".repeat(n)}`,
  binary: (n) => `1${" + 1".repeat(n)}`,
  unary: (n) => `${"- ".repeat(n)}1`,
  pipe: (n) => `1${" | it".repeat(n)}`,
  list: (n) => `${"[".repeat(n)}1${"]".repeat(n)}`,
  call: (n) => `${"flatten(".repeat(n)}customers${")".repeat(n)}`,
  coalesce: (n) => `1${" ?? 1".repeat(n)}`,
  assert: (n) => `1${"!".repeat(n)}`,
  projection: (n) => `customers${".{id}".repeat(n)}`,
};

for (const [name, make] of Object.entries(constructs)) {
  test(`a ${name} query at the depth limit runs without a trap`, () => {
    const tooDeep = (n) => {
      const run = compiler.runQuery(make(n));
      return !run.ok && run.error.message === "expression nested too deeply";
    };
    // The deepest query the parser accepts, by bisection.
    let low = 1;
    let high = 1000;
    assert.equal(tooDeep(low), false);
    assert.equal(tooDeep(high), true);
    while (high - low > 1) {
      const middle = Math.floor((low + high) / 2);
      if (tooDeep(middle)) high = middle;
      else low = middle;
    }
    // Each stage handles it: a run, a check, and one level more is the depth error.
    const check = compiler.checkQuery(make(low));
    assert.ok(check.error !== null || check.spans !== null);
    assert.equal(compiler.checkQuery(make(high)).error?.message, "expression nested too deeply");
    assert.equal(compiler.isBroken, false);
  });
}
