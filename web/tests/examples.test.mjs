/**
 * Validates every runnable site example by running it through the NQL
 * interpreter via Pyodide (Node.js): the playground examples and `runs: true`
 * snippets from landingExamples.json, and the tour queries from
 * tourExamples.json (whose results scripts/tour-results.mjs records at build
 * time).
 *
 * The JSON files are the single source of truth — both the pages and this test
 * read from them, so they cannot drift.
 *
 * Run with `npm test`.
 */

import assert from "node:assert/strict";
import { before, test } from "node:test";

import { loadNql } from "../scripts/nqlNode.mjs";
import { landing, siteQueries } from "./siteQueries.mjs";

test("landingExamples.json snippets have a boolean `runs` and a string `query`", () => {
  for (const [name, s] of Object.entries(landing.snippets)) {
    assert.equal(typeof s.runs, "boolean", `snippet "${name}": runs`);
    assert.equal(typeof s.query, "string", `snippet "${name}": query`);
  }
});

const queries = Object.values(siteQueries).flat();

let nql;

before(async () => {
  nql = await loadNql();
});

for (const query of queries) {
  test(JSON.stringify(query), () => {
    nql.run(query);
  });
}
