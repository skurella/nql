/**
 * Checks that every site example query, and some edge cases, survive
 * playgroundHref -> URL parsing -> queryFromHash unchanged, in links that do
 * not end in punctuation (which linkifiers drop).
 *
 * Run with `npm test` (Node 22.18+, for .ts imports).
 */

import assert from "node:assert/strict";
import { readFileSync } from "fs";
import { test } from "node:test";
import { join, dirname } from "path";
import { fileURLToPath } from "url";

import { playgroundHref, queryFromHash } from "../lib/playgroundLink.ts";

const webDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const examples = JSON.parse(readFileSync(join(webDir, "lib/languageExamples.json"), "utf8"));
const landing = JSON.parse(readFileSync(join(webDir, "lib/landingExamples.json"), "utf8"));
const tour = JSON.parse(readFileSync(join(webDir, "lib/tourExamples.json"), "utf8"));
const queries = [
  ...examples.planned.flatMap((s) => s.examples.map((ex) => ex.query)),
  ...tour.parts.flatMap((part) => part.steps.flatMap((step) => step.examples.map((ex) => ex.query))),
  ...landing.playground,
  ...Object.values(landing.snippets).map((s) => s.query),
  "{name: \"Zoë\", greeting: \"こんにちは 👋\"}\n  .{*}",
  "a + b & c = d # e % f ? g / h",
  "trailing space ",
  "trailing paren(x)",
];

for (const query of queries) {
  test(JSON.stringify(query), () => {
    const href = playgroundHref(query);
    assert.equal(queryFromHash(new URL(href, "https://nql.dev").hash), query, href);
    assert.match(href, /[A-Za-z0-9]$/, `link must not end in punctuation: ${href}`);
  });
}

test("a lone surrogate becomes U+FFFD instead of making encodeURIComponent throw", () => {
  assert.equal(queryFromHash(new URL(playgroundHref("a\uD800"), "https://nql.dev").hash), "a\uFFFD");
});
