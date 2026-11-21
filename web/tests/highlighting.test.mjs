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

// `and`/`or` are operators only after an operand; elsewhere the grammar reads
// them as names, so they are coloured like any other name in that position.
const tokenCases = [
  ["{x: 1}.{and}", [["and", "name"]]],
  ["{and: true}.{x: and and and}", [["and", "fieldDef"], ["and", "name"], ["and", "keyword"], ["and", "name"]]],
  ["{or: 1}.{or, y: or + 1}", [["or", "fieldDef"], ["or", "name"], ["or", "name"]]],
  ["a and(b)", [["and", "keyword"]]],
  ["(a) or b::int or $p or\n  not c", [["or", "keyword"], ["or", "keyword"], ["or", "keyword"]]],
  ["x.or -- or\n  or y", [["or", "field"], ["or", "keyword"]]],
  ["a\n  and b", [["and", "keyword"]]],
  ["a -- c\n and b", [["and", "keyword"]]],
  ["x::int? and y", [["and", "keyword"]]],
  ['f(x) or "s" or xs[a] and true', [["or", "keyword"], ["or", "keyword"], ["and", "keyword"]]],
  ["{x: not and, y: -or}", [["and", "name"], ["or", "name"]]],
  ["group(x, by: and)", [["and", "name"]]],
];

for (const [query, expected] of tokenCases) {
  test(`and/or in ${JSON.stringify(query)}`, () => {
    const spans = tokenizeNql(query).filter((s) => s.text === "and" || s.text === "or");
    assert.deepEqual(spans.map((s) => [s.text, s.token]), expected);
  });
}

// `?.` and `?[` are steps; `??` wins over `?.`, and a lone `?` is invalid.
const questionCases = [
  ["a??.5", [["a", "name"], ["??", "operator"], [".5", "number"]]],
  ["x?.f", [["x", "name"], ["?.", "punctuation"], ["f", "field"]]],
  ["x?[p]", [["x", "name"], ["?", "punctuation"], ["[", "bracket"], ["p", "name"], ["]", "bracket"]]],
  ["x ? y", [["x", "name"], ["?", "invalid"], ["y", "name"]]],
];

for (const [query, expected] of questionCases) {
  test(`question marks in ${JSON.stringify(query)}`, () => {
    const spans = tokenizeNql(query).filter((s) => s.text.trim() !== "");
    assert.deepEqual(spans.map((s) => [s.text, s.token]), expected);
  });
}
