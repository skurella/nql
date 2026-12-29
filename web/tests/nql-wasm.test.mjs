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

/** Silences console.error while `fn` runs: a trap is reported there. */
async function quietly(fn) {
  const originalError = console.error;
  console.error = () => {};
  try {
    return await fn();
  } finally {
    console.error = originalError;
  }
}

/** A session whose listed methods panic in Rust, as a bug in the compiler would; the rest are the real session's. */
function panickingSession(real, glue, methods) {
  const session = {};
  for (const name of ["run", "run_facts", "check", "check_spans", "schema"]) {
    session[name] = methods.includes(name) ? () => glue.panic_for_test() : (query) => real[name](query);
  }
  return session;
}

/** A compiler on its own new instance, never one an earlier compiler or rebuild used. */
const instances = new Set([compiler.currentGlue]);
async function freshCompiler(loader = nodeLoader) {
  const fresh = await WasmCompiler.create(loader, sampleCatalogJson);
  assert.equal(instances.has(fresh.currentGlue), false, "a new compiler starts on a new instance");
  instances.add(fresh.currentGlue);
  return fresh;
}

test("each compiler, and each rebuild, has an instance of its own", async () => {
  const first = await freshCompiler();
  const second = await freshCompiler();
  assert.notEqual(first.currentGlue, second.currentGlue);
  const glueBefore = first.currentGlue;
  first.session = panickingSession(first.session, glueBefore, ["run"]);
  await quietly(async () => {
    assert.throws(() => first.runQuery("1"), WebAssembly.RuntimeError);
    await first.ready();
  });
  instances.add(first.currentGlue);
  assert.equal([glueBefore, second.currentGlue].includes(first.currentGlue), false, "a rebuild is a new instance");
  // A compiler created after a trap starts on a new instance, not the trapped one.
  const third = await freshCompiler();
  assert.equal(third.runQuery("1 + 1").result, 2);
  assert.equal(second.runQuery("1 + 1").result, 2);
});

test("a panic is recovered from: the next query runs", async () => {
  const fresh = await freshCompiler();
  const glueBefore = fresh.currentGlue;
  fresh.session = panickingSession(fresh.session, glueBefore, ["run", "check"]);
  await quietly(async () => {
    assert.throws(() => fresh.runQuery("1 + 1"), WebAssembly.RuntimeError);
    assert.equal(fresh.isBroken, true);
    // The check while typing finds nothing; a run throws while it rebuilds.
    assert.deepEqual(fresh.checkQuery("1"), { error: null, spans: null });
    assert.throws(() => fresh.runQuery("1 + 1"), /restarting/);
    await fresh.ready();
  });
  assert.equal(fresh.isBroken, false);
  assert.notEqual(fresh.currentGlue, glueBefore, "a fresh glue instance");
  instances.add(fresh.currentGlue);
  assert.equal(fresh.runQuery("1 + 1").result, 2);
  assert.equal(fresh.checkQuery("customers.{id}").error, null);
});

test("a panic in an optional fact of a run leaves the fact out, not the result", async () => {
  const fresh = await freshCompiler();
  const glueBefore = fresh.currentGlue;
  fresh.session = panickingSession(fresh.session, glueBefore, ["run_facts"]);
  await quietly(async () => {
    const run = fresh.runQuery("customers.{id}");
    assert.equal(run.ok, true);
    assert.deepEqual(Object.keys(run), ["ok", "result", "plan"]);
    assert.equal(fresh.isBroken, true);
    await fresh.ready();
  });
  instances.add(fresh.currentGlue);
  assert.deepEqual(Object.keys(fresh.runQuery("customers.{id}")), ["ok", "result", "plan", "plan_graph", "result_type"]);
});

test("a panic in the hover types leaves the check's error part, which is null for a query without one", async () => {
  const fresh = await freshCompiler();
  const glueBefore = fresh.currentGlue;
  fresh.session = panickingSession(fresh.session, glueBefore, ["check_spans"]);
  await quietly(async () => {
    // A query with an error does not reach the hover types: its error is kept.
    assert.equal(fresh.checkQuery("{x: 1").error?.kind, "parse");
    assert.equal(fresh.isBroken, false);
    assert.deepEqual(fresh.checkQuery("customers.{id}"), { error: null, spans: null });
    assert.equal(fresh.isBroken, true);
    await fresh.ready();
  });
  instances.add(fresh.currentGlue);
  assert.notEqual(fresh.checkQuery("customers.{id}").spans, null);
});

test("a panic describing the schema leaves the compiler without a schema, on a new instance", async () => {
  let imports = 0;
  const loader = {
    importGlue: async () => {
      const glue = await nodeLoader.importGlue();
      if (imports++ > 0) return glue;
      // The first instance panics in `schema`, which traps it for good.
      class Trapping extends glue.Session {
        schema() {
          glue.panic_for_test();
        }
      }
      return { ...glue, Session: Trapping };
    },
    instantiate: (glue) => nodeLoader.instantiate(glue),
  };
  const fresh = await quietly(() => freshCompiler(loader));
  assert.equal(imports, 2);
  assert.equal(fresh.schema, null);
  assert.equal(fresh.isBroken, false);
  assert.equal(fresh.runQuery("1 + 1").result, 2);
  assert.notEqual(fresh.checkQuery("customers.{id}").spans, null);
});

test("a RangeError from the engine's stack is handled as a trap", async () => {
  const fresh = await freshCompiler();
  const session = panickingSession(fresh.session, fresh.currentGlue, []);
  session.run = () => { throw new RangeError("Maximum call stack size exceeded"); };
  fresh.session = session;
  await quietly(async () => {
    assert.throws(() => fresh.runQuery("1"), RangeError);
    await fresh.ready();
  });
  instances.add(fresh.currentGlue);
  assert.equal(fresh.runQuery("1 + 1").result, 2);
});

test("a float result keeps NaN and the infinities, which JSON would write as null", () => {
  assert.equal(compiler.runQuery("1e999").result, Infinity);
  assert.equal(compiler.runQuery("-1e999").result, -Infinity);
  assert.ok(Number.isNaN(compiler.runQuery("1e999 - 1e999").result));
});

/**
 * The constructs that recurse: those of rust/crates/nql/src/plan/builder_tests.rs,
 * and `?` and casts, which mostly do not type-check.
 */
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
  optional: (n) => `1${" ?".repeat(n)}`,
  cast: (n) => `1${"::int".repeat(n)}`,
  "safe cast": (n) => `1${"::?int".repeat(n)}`,
  "nested cast": (n) => `${"1::(".repeat(n)}int${")".repeat(n)}`,
  "optional cast target": (n) => `1::int${" ?".repeat(n)}`,
  "list type": (n) => `${"list(".repeat(n)}int${")".repeat(n)}`,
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
