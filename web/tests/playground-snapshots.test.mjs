/**
 * Snapshots of what the playground shows for every query on the site and in
 * python/tests/queries.py: the text plan, the plan graph with its source spans,
 * the result and its type, the hover types and errors, as the playground's
 * interface returns them. Also the schema panel of each catalog. Site queries
 * run on the sample catalog; each family and equivalence list of
 * python/tests/queries.py (its `CORPUS`) on the catalog it names, as the Python
 * tests run them. A corpus test is named by its entry's `name`.
 *
 * The snapshot file is Python's: the Pyodide tests below keep it with
 * `t.assert.snapshot`. The playground runs the Rust compiler, so the tests of
 * the "wasm" suite compare what it shows with each block Python gives in the
 * same process (so they hold in a run that rewrites the snapshot too), after
 * the rule for the one text that differs by design (a literal and a scan key
 * in the text plan's lines: Python writes `'a'` and `True`, Rust `"a"` and
 * `true`). A query whose block still differs is in tests/wasm-divergent-queries.json with
 * the kind of outcome Rust gives it; a listed query that matches fails the test,
 * so the list cannot go stale.
 *
 * The text is rendered through `resultJson`, which cannot show NaN or an
 * infinity (written `null`), a bigint against a number, `-0` or key order. So
 * the raw `run`, `check` and `schema` values of Pyodide and the Rust compiler
 * are also compared strictly (tests/support/strictCompare.mjs), apart from the
 * listed queries, and `schema` for every catalog of the corpus: a Python None is `undefined`, which counts as `null` where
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
import { snapshotEntries } from "./snapshotEntries.mjs";
import { corpus, corpusEntries } from "./support/corpus.mjs";
import { describeSchema, renderQuery, showQuery } from "./support/describeQuery.mjs";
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
const familyEntries = corpusEntries;
const schemaCatalogs = ["sample", "university"];

// What Python shows for each query, run once: the snapshot tests and the wasm suite both read it,
// whichever of them `--test-name-pattern` picks.
const pythonShown = new Map();
function showPython(catalog, query) {
  const key = `${catalog}\n${query}`;
  if (!pythonShown.has(key)) pythonShown.set(key, showQuery(pyodide, catalog, query));
  return pythonShown.get(key);
}

// The Python implementation: its own snapshot.
const declareQueries = ({ name, catalog, queries }) =>
  snapshots.test(name, (t) => {
    snapshot(t, queries.map((query) => renderQuery(query, showPython(catalog, query))));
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

// The Rust compiler, against what Python shows.
describe("wasm", () => {
  const divergent = JSON.parse(readFileSync(join(testDir, "wasm-divergent-queries.json"), "utf8"));
  const counts = { matched: 0, divergentListed: 0, failing: 0, strictCompared: 0, strictSchemas: 0 };
  const listedUsed = new Set();

  // Python's run and check of a query as the Rust compiler should give them.
  const expectedShown = (catalog, query) => {
    const { run, check } = showPython(catalog, query);
    return { run: pyodideRun(run, wasm.glue.rust_literals_of_python_plan), check: pyodideCheck(check) };
  };

  const allEntries = [...siteEntries, ...familyEntries.map((entry) => ({ ...entry, name: `${QUERIES_SUITE} > ${entry.name}` }))];
  for (const { name, catalog, queries } of allEntries) {
    test(name, () => {
      const listed = new Map((divergent[name] ?? []).map(({ query, rust }) => [query, rust]));
      const problems = [];
      for (const query of queries) {
        const python = expectedShown(catalog, query);
        const rust = showQuery(wasm, catalog, query);
        const expected = renderQuery(query, python);
        const actual = renderQuery(query, rust);
        if (listed.has(query)) {
          listedUsed.add(`${name}\n${query}`);
          const kind = rust.run.ok ? "ok" : rust.run.error.kind;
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
      }
      assert.deepEqual(problems, [], `${name}`);
    });
  }

  // Values the snapshot text cannot tell apart, through the strict comparison.
  const STRICT_QUERIES = [
    { catalog: "sample", queries: ["1e999", "-1e999", "1e999 - 1e999", "-0.0", "9007199254740993 + 0", "{a: 1e999 - 1e999, b: -0.0}", "[1e999 - 1e999, -0.0, 1.5]"] },
    { catalog: "casts", queries: ["big", "{x: big, y: -0.0}", "[big, big]"] },
  ];
  for (const { catalog, queries } of STRICT_QUERIES) {
    test(`strict raw comparison: ${catalog}`, () => {
      const problems = [];
      for (const query of queries) {
        const difference = strictDifference(expectedShown(catalog, query), showQuery(wasm, catalog, query));
        counts.strictCompared++;
        if (difference !== null) problems.push(`${JSON.stringify(query)}: the raw values differ at ${difference}`);
      }
      assert.deepEqual(problems, []);
    });
  }

  // The schema panel of every catalog of the corpus; the text too for those with a snapshot.
  for (const name of Object.keys(corpus.catalogs)) {
    test(`schema panel: ${name} catalog`, () => {
      if (schemaCatalogs.includes(name)) assert.equal(describeSchema(wasm, name), describeSchema(pyodide, name));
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
    console.log(`wasm vs Python: ${counts.matched} matched, ${counts.divergentListed} divergent (listed), ${counts.failing} failing; raw values compared strictly: ${counts.strictCompared} queries, ${counts.strictSchemas} schemas`);
  });
});
