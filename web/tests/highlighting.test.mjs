/**
 * Checks the NQL syntax highlighter (lib/nqlLanguage.ts) against every example
 * query in languageExamples.json, tourExamples.json and landingExamples.json
 * (playground examples and every snippet): the tokens must
 * reproduce the source exactly and none may be `invalid`. Catches the
 * highlighter falling behind the grammar or the spec.
 *
 * Run with `npm test` (Node 22.18+, for .ts imports).
 */

import assert from "node:assert/strict";
import { readFileSync } from "fs";
import { test } from "node:test";
import { join, dirname } from "path";
import { fileURLToPath } from "url";

import { tokenizeNql } from "../lib/nqlLanguage.ts";

const webDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const examples = JSON.parse(readFileSync(join(webDir, "lib/languageExamples.json"), "utf8"));
const landing = JSON.parse(readFileSync(join(webDir, "lib/landingExamples.json"), "utf8"));
const tour = JSON.parse(readFileSync(join(webDir, "lib/tourExamples.json"), "utf8"));
const queries = [
  ...examples.planned.flatMap((section) => section.examples.map((ex) => ex.query)),
  ...tour.steps.flatMap((step) => step.examples.map((ex) => ex.query)),
  ...landing.playground,
  ...Object.values(landing.snippets).map((s) => s.query),
];

for (const query of queries) {
  test(JSON.stringify(query), () => {
    const spans = tokenizeNql(query);
    assert.equal(spans.map((s) => s.text).join(""), query, "tokens reassemble to the source");
    assert.deepEqual(spans.filter((s) => s.token === "invalid").map((s) => s.text), [], "no invalid tokens");
  });
}
