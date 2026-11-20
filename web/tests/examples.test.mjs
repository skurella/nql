/**
 * Validates every runnable site example by running it through the NQL
 * interpreter via Pyodide (Node.js): the playground examples and `runs: true`
 * snippets from landingExamples.json, the tour queries from
 * tourExamples.json (whose results scripts/tour-results.mjs records at build
 * time) and the explainer's queries from explainerExamples.json (whose traces
 * scripts/explainer-traces.mjs records).
 *
 * The JSON files are the single source of truth — both the pages and this test
 * read from them, so they cannot drift.
 *
 * Run with `npm test`.
 */

import assert from "node:assert/strict";
import { readFileSync } from "fs";
import { before, test } from "node:test";
import { join, dirname } from "path";
import { fileURLToPath } from "url";

import { loadNql } from "../scripts/nqlNode.mjs";

const webDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const landing = JSON.parse(readFileSync(join(webDir, "lib/landingExamples.json"), "utf8"));
const tour = JSON.parse(readFileSync(join(webDir, "lib/tourExamples.json"), "utf8"));
const explainer = JSON.parse(readFileSync(join(webDir, "lib/explainerExamples.json"), "utf8"));

test("landingExamples.json snippets have a boolean `runs` and a string `query`", () => {
  for (const [name, s] of Object.entries(landing.snippets)) {
    assert.equal(typeof s.runs, "boolean", `snippet "${name}": runs`);
    assert.equal(typeof s.query, "string", `snippet "${name}": query`);
  }
});

const queries = [
  ...landing.playground,
  ...Object.values(landing.snippets).filter((s) => s.runs).map((s) => s.query),
  ...tour.steps.flatMap((step) => step.examples.map((ex) => ex.query)),
  ...explainer.examples.map((ex) => ex.query),
];

let nql;

before(async () => {
  nql = await loadNql();
});

for (const query of queries) {
  test(JSON.stringify(query), () => {
    nql.run(query);
  });
}
