/**
 * Records, for every explainer query (lib/explainerExamples.json), the steps
 * the builder takes and the plan they build, into
 * lib/.generated/explainerTraces.json. Runs after stage-assets, which it
 * needs; fails on any query that fails.
 */

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { loadNql } from "./nqlNode.mjs";

const webDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const explainer = JSON.parse(readFileSync(join(webDir, "lib/explainerExamples.json"), "utf8"));
const outPath = join(webDir, "lib/.generated/explainerTraces.json");

const nql = await loadNql();
const traces = {};
for (const { id, query } of explainer.examples) {
  try {
    traces[query] = nql.trace(query);
  } catch (error) {
    console.error(`Explainer query failed ("${id}"): ${JSON.stringify(query)}`);
    throw error;
  }
}

mkdirSync(dirname(outPath), { recursive: true });
writeFileSync(outPath, JSON.stringify(traces) + "\n");
console.log(`Wrote the traces of ${Object.keys(traces).length} explainer queries to lib/.generated/explainerTraces.json`);
