/**
 * Runs every language-tour query (lib/tourExamples.json) through the
 * interpreter and writes what the tour shows to lib/.generated/tourResults.json:
 * each query's result, result type and hover spans, and the sample schema.
 * Runs after stage-assets, which it needs; fails on any query that fails.
 */

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { loadNql } from "./nqlNode.mjs";

const webDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const tour = JSON.parse(readFileSync(join(webDir, "lib/tourExamples.json"), "utf8"));
const outPath = join(webDir, "lib/.generated/tourResults.json");

const nql = await loadNql();
const examples = {};
for (const step of tour.steps) {
  for (const { query } of step.examples) {
    try {
      examples[query] = nql.describe(query);
    } catch (error) {
      console.error(`Tour query failed (step "${step.id}"): ${JSON.stringify(query)}`);
      throw error;
    }
  }
}

mkdirSync(dirname(outPath), { recursive: true });
writeFileSync(outPath, JSON.stringify({ schema: nql.schema(), examples }) + "\n");
console.log(`Wrote the results of ${Object.keys(examples).length} tour queries to lib/.generated/tourResults.json`);
