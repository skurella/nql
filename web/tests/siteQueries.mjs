/**
 * The site's runnable queries, by the file they come from: the playground
 * examples and `runs: true` snippets from landingExamples.json, and the tour
 * queries from tourExamples.json. languageExamples.json holds only planned
 * syntax, which cannot run.
 */

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const webDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (file) => JSON.parse(readFileSync(join(webDir, "lib", file), "utf8"));

export const landing = read("landingExamples.json");
const tour = read("tourExamples.json");

export const siteQueries = {
  "landingExamples.json": [
    ...landing.playground,
    ...Object.values(landing.snippets).filter((s) => s.runs).map((s) => s.query),
  ],
  "tourExamples.json": tour.parts.flatMap((part) => part.steps.flatMap((step) => step.examples.map((ex) => ex.query))),
};
