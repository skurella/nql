/**
 * Checks that every site example query, and some edge cases, survive
 * playgroundHref -> URL parsing -> queryFromHash unchanged, in links that do
 * not end in punctuation (which linkifiers drop).
 *
 * Run: node scripts/check-playground-link.mjs   (Node 22.18+, for .ts imports)
 */

import { readFileSync } from "fs";
import { join, dirname } from "path";
import { fileURLToPath } from "url";

import { playgroundHref, queryFromHash } from "../lib/playgroundLink.ts";

const webDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const examples = JSON.parse(readFileSync(join(webDir, "lib/languageExamples.json"), "utf8"));
const landing = JSON.parse(readFileSync(join(webDir, "lib/landingExamples.json"), "utf8"));
const queries = [
  ...[...examples.supported, ...examples.planned].flatMap((s) => s.examples.map((ex) => ex.query)),
  ...landing.playground,
  ...Object.values(landing.snippets).map((s) => s.query),
  "{name: \"Zoë\", greeting: \"こんにちは 👋\"}\n  .{*}",
  "a + b & c = d # e % f ? g / h",
  "trailing space ",
  "trailing paren(x)",
];

let failures = 0;
for (const query of queries) {
  const href = playgroundHref(query);
  const decoded = queryFromHash(new URL(href, "https://nql.dev").hash);
  if (decoded !== query || !/[A-Za-z0-9]$/.test(href)) {
    failures++;
    console.log(`✗ ${JSON.stringify(query)} -> ${href} -> ${JSON.stringify(decoded)}`);
  }
}
// A lone surrogate becomes U+FFFD instead of making encodeURIComponent throw.
if (queryFromHash(new URL(playgroundHref("a\uD800"), "https://nql.dev").hash) !== "a\uFFFD") {
  failures++;
  console.log("✗ lone surrogate");
}

if (failures > 0) process.exit(1);
console.log(`playground links: ${queries.length} queries round-trip`);
