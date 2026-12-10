/**
 * Snapshots of what the playground shows for every query on the site and in
 * python/tests/queries.py: the text plan, the plan graph with its source spans,
 * the result and its type, the hover types and errors, as the playground's
 * interface returns them. Also the schema panel of each catalog. Site queries
 * run on the sample catalog; each family of python/tests/queries.py on the
 * catalog it names in python/tests/catalogs.py, as the Python tests run them.
 *
 * The snapshot file is Python's: the Pyodide tests below keep it with
 * `t.assert.snapshot`. The playground runs the Rust compiler, so the tests of
 * the "wasm" suite compare what it shows with each committed block, after the
 * rule for the one text that differs by design (a literal and a scan key in
 * the text plan: Python writes `'a'` and `True`, Rust `"a"` and `true`). A
 * query whose block still differs is in tests/wasm-divergent-queries.json with
 * the kind of outcome Rust gives it; a listed query that matches fails the test,
 * so the list cannot go stale.
 *
 * The text is rendered through `resultJson`, which cannot show NaN or an
 * infinity (written `null`), a bigint against a number, `-0` or key order. So
 * the raw `run`, `check` and `schema` values of Pyodide and the Rust compiler
 * are also compared strictly (tests/support/strictCompare.mjs), apart from the
 * listed queries: a Python None is `undefined`, which counts as `null` where
 * rust/SPIKE.md's contract says null, and the plan's literals are rewritten,
 * as above; nothing else is.
 *
 * A change to what a query plans, returns or types in Python shows up as a
 * diff of tests/playground-snapshots.test.mjs.snapshot. After an intended
 * change, rewrite the snapshots with `npm run test:update-snapshots` and
 * review the diff. Update without `--test-name-pattern`: node:test rewrites
 * the whole file with only the tests that ran.
 *
 * Run with `npm test` (Node 22.18+, for .ts imports and snapshots).
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { after, describe, test } from "node:test";
import { fileURLToPath } from "node:url";

import { siteQueries } from "./siteQueries.mjs";
import { committedSnapshot, snapshotEntries } from "./snapshotEntries.mjs";
import { corpusEntries } from "./support/corpus.mjs";
import { describeQuery, describeSchema } from "./support/describeQuery.mjs";
import { loadPyodideBridge } from "./support/pyodideBridge.mjs";
import { pyodideCheck, pyodideRun, strictDifference } from "./support/strictCompare.mjs";
import { loadWasmBridge } from "./support/wasmBridge.mjs";

const testDir = dirname(fileURLToPath(import.meta.url));
const snapshots = snapshotEntries(import.meta.url);

// Loaded before the tests are declared, so the corpus lists are tests of their
// own that `--test-name-pattern` can pick out.
const pyodide = await loadPyodideBridge();
const wasm = await loadWasmBridge();

// The site's queries all run; these show how each kind of error does not on the sample catalog.
const ERROR_QUERIES = [
  "{x: 1",
  "customers.{\n  name,\n  nope\n}",
  "{x: 1}.{a: y}",
  "1 // 0",
];

const QUERIES_SUITE = "python/tests/queries.py";

/** Every snapshot test's name with the catalog and queries it runs. */
const siteEntries = [
  ...Object.entries(siteQueries).map(([file, queries]) => ({ name: `site: ${file}`, catalog: "sample", queries })),
  { name: "errors", catalog: "sample", queries: ERROR_QUERIES },
];
const familyEntries = corpusEntries.map(([name, queries]) => ({ name, catalog: name, queries }));
const schemaCatalogs = ["sample", "university"];

// The Python implementation: its own snapshot.
const declareQueries = ({ name, catalog, queries }) =>
  snapshots.test(name, (t) => {
    snapshot(t, queries.map((query) => describeQuery(pyodide, catalog, query)));
  });
siteEntries.forEach(declareQueries);
snapshots.describe(QUERIES_SUITE, () => familyEntries.forEach(declareQueries));

for (const name of schemaCatalogs) {
  snapshots.test(`schema panel: ${name} catalog`, (t) => {
    snapshot(t, [describeSchema(pyodide, name)]);
  });
}

snapshots.testNoStaleEntries();

/** Writes the blocks as is, not JSON-escaped, so the snapshot file diffs line by line. */
function snapshot(t, blocks) {
  t.assert.snapshot(`\n${blocks.join("\n\n")}\n`, { serializers: [(value) => value] });
}

// The Rust compiler, against the committed snapshot.
describe("wasm", () => {
  const committed = committedSnapshot(import.meta.url);
  const divergent = JSON.parse(readFileSync(join(testDir, "wasm-divergent-queries.json"), "utf8"));
  const counts = { matched: 0, divergentListed: 0, failing: 0, strictCompared: 0, strictSchemas: 0 };
  const listedUsed = new Set();

  const allEntries = [...siteEntries, ...familyEntries.map((entry) => ({ ...entry, name: `${QUERIES_SUITE} > ${entry.name}` }))];
  for (const { name, catalog, queries } of allEntries) {
    test(name, () => {
      const entry = committed[`${name} 1`];
      assert.notEqual(entry, undefined, `no committed snapshot for ${name}`);
      const blocks = entry.slice(2, -2).split("\n\n");
      assert.equal(blocks.length, queries.length, `${name}: the committed snapshot has ${blocks.length} blocks`);
      const listed = new Map((divergent[name] ?? []).map(({ query, rust }) => [query, rust]));
      const problems = [];
      queries.forEach((query, index) => {
        const expected = wasm.glue.rust_literals_of_python_plan(blocks[index]);
        const actual = describeQuery(wasm, catalog, query);
        if (listed.has(query)) {
          listedUsed.add(`${name}\n${query}`);
          const run = wasm.run(catalog, query);
          const kind = run.ok ? "ok" : run.error.kind;
          if (actual === expected) {
            counts.failing++;
            problems.push(`${JSON.stringify(query)} is listed as divergent but matches`);
          } else if (kind !== listed.get(query)) {
            counts.failing++;
            problems.push(`${JSON.stringify(query)}: Rust gives ${kind}, the list says ${listed.get(query)}`);
          } else {
            counts.divergentListed++;
          }
        } else if (actual === expected) {
          counts.matched++;
          // The same values, not only the same text.
          const python = { run: pyodideRun(pyodide.run(catalog, query), wasm.glue.rust_literals_of_python_plan), check: pyodideCheck(pyodide.check(catalog, query)) };
          const rust = { run: wasm.run(catalog, query), check: wasm.check(catalog, query) };
          const difference = strictDifference(python, rust);
          counts.strictCompared++;
          if (difference !== null) {
            counts.failing++;
            problems.push(`${JSON.stringify(query)}: the raw values differ at ${difference}`);
          }
        } else {
          counts.failing++;
          problems.push(`${JSON.stringify(query)} differs from Python's:\n--- python (after the rule)\n${expected}\n--- rust\n${actual}`);
        }
      });
      assert.deepEqual(problems, [], `${name}`);
    });
  }

  // Values the snapshot text cannot tell apart, through the strict comparison.
  const STRICT_QUERIES = [
    { catalog: "sample", queries: ["1e999", "-1e999", "1e999 - 1e999", "-0.0", "9007199254740993 + 0", "{a: 1e999 - 1e999, b: -0.0}", "[1e999 - 1e999, -0.0, 1.5]"] },
    { catalog: "CAST_QUERIES", queries: ["big", "{x: big, y: -0.0}", "[big, big]"] },
  ];
  for (const { catalog, queries } of STRICT_QUERIES) {
    test(`strict raw comparison: ${catalog}`, () => {
      const problems = [];
      for (const query of queries) {
        const python = { run: pyodideRun(pyodide.run(catalog, query), wasm.glue.rust_literals_of_python_plan), check: pyodideCheck(pyodide.check(catalog, query)) };
        const rust = { run: wasm.run(catalog, query), check: wasm.check(catalog, query) };
        const difference = strictDifference(python, rust);
        counts.strictCompared++;
        if (difference !== null) problems.push(`${JSON.stringify(query)}: the raw values differ at ${difference}`);
      }
      assert.deepEqual(problems, []);
    });
  }

  for (const name of schemaCatalogs) {
    test(`schema panel: ${name} catalog`, () => {
      const entry = committed[`schema panel: ${name} catalog 1`];
      assert.equal(`\n\n${describeSchema(wasm, name)}\n\n`, entry);
      assert.equal(strictDifference(pyodide.schema(name), wasm.schema(name)), null);
      counts.strictSchemas++;
    });
  }

  test("every listed divergent query is in the corpus", () => {
    const stale = [];
    for (const [name, list] of Object.entries(divergent)) {
      for (const { query } of list) if (!listedUsed.has(`${name}\n${query}`)) stale.push(`${name}: ${JSON.stringify(query)}`);
    }
    assert.deepEqual(stale, []);
  });

  after(() => {
    assert.ok(counts.strictCompared > 0);
    console.log(`wasm vs the committed snapshot: ${counts.matched} matched, ${counts.divergentListed} divergent (listed), ${counts.failing} failing; raw values compared strictly: ${counts.strictCompared} queries, ${counts.strictSchemas} schemas`);
  });
});
