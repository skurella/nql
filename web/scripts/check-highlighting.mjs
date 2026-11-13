/**
 * Checks the NQL syntax highlighter (lib/nqlLanguage.ts) against every example
 * query in languageExamples.json (supported and planned) and landingExamples.json
 * (playground examples and every snippet): the tokens must
 * reproduce the source exactly and none may be `invalid`. Catches the
 * highlighter falling behind the grammar or the spec.
 *
 * Run: node scripts/check-highlighting.mjs   (Node 22.18+, for .ts imports)
 * Exit code 1 on any failure.
 */

import { readFileSync } from "fs";
import { join, dirname } from "path";
import { fileURLToPath } from "url";

import { tokenizeNql } from "../lib/nqlLanguage.ts";

const webDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const examples = JSON.parse(readFileSync(join(webDir, "lib/languageExamples.json"), "utf8"));
const landing = JSON.parse(readFileSync(join(webDir, "lib/landingExamples.json"), "utf8"));
const queries = [
  ...[...examples.supported, ...examples.planned].flatMap((section) =>
    section.examples.map((ex) => ex.query),
  ),
  ...landing.playground,
  ...Object.values(landing.snippets).map((s) => s.query),
];

let failures = 0;
for (const query of queries) {
  const spans = tokenizeNql(query);
  const roundTrip = spans.map((s) => s.text).join("");
  const invalid = spans.filter((s) => s.token === "invalid").map((s) => s.text);
  if (roundTrip !== query || invalid.length > 0) {
    failures++;
    console.log(`✗ ${JSON.stringify(query)}`);
    if (roundTrip !== query) console.log(`    tokens reassemble to ${JSON.stringify(roundTrip)}`);
    if (invalid.length > 0) console.log(`    invalid tokens: ${invalid.map((t) => JSON.stringify(t)).join(", ")}`);
  }
}

console.log(`\n${queries.length - failures}/${queries.length} examples highlight cleanly.`);
process.exit(failures > 0 ? 1 : 0);
