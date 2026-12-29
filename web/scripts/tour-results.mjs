/**
 * Runs every language-tour query (lib/tourExamples.json) through the
 * interpreter and writes what the tour shows to lib/.generated/tourResults.ts
 * (see tourRecording.mjs). Runs after stage-assets, which it needs; fails on
 * any query that fails.
 */

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { loadNql } from "./nqlNode.mjs";
import { tourResultsModule } from "./tourRecording.mjs";

const webDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const tour = JSON.parse(readFileSync(join(webDir, "lib/tourExamples.json"), "utf8"));
const outPath = join(webDir, "lib/.generated/tourResults.ts");

const nql = await loadNql();
// A query's first step, for the error message.
const stepOf = new Map();
for (const step of tour.parts.flatMap((part) => part.steps)) {
  for (const { query } of step.examples) if (!stepOf.has(query)) stepOf.set(query, step.id);
}
const source = tourResultsModule(nql, [...stepOf.keys()], (query) => {
  console.error(`Tour query failed (step "${stepOf.get(query)}"): ${JSON.stringify(query)}`);
});

mkdirSync(dirname(outPath), { recursive: true });
writeFileSync(outPath, source);
console.log(`Wrote the results of ${stepOf.size} tour queries to lib/.generated/tourResults.ts`);
