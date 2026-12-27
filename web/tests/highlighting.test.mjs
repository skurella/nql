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
  ...tour.parts.flatMap((part) => part.steps.flatMap((step) => step.examples.map((ex) => ex.query))),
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
  ["x! and y.z! or not w", [["and", "keyword"], ["or", "keyword"]]],
  ["int? and list(text)? or y", [["and", "keyword"], ["or", "keyword"]]],
  ["x != y and z", [["and", "keyword"]]],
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

// `->` enters a list, so a name after it is a field, as after `.`.
test("paths", () => {
  const spans = tokenizeNql("{a: b->c.d, e: f->and - g}").filter((s) => s.token !== null && s.token !== "bracket");
  assert.deepEqual(spans.map((s) => [s.text, s.token]), [
    ["a", "fieldDef"], [":", "punctuation"], ["b", "name"], ["->", "punctuation"], ["c", "field"],
    [".", "punctuation"], ["d", "field"], [",", "punctuation"], ["e", "fieldDef"], [":", "punctuation"],
    ["f", "name"], ["->", "punctuation"], ["and", "field"], ["-", "operator"], ["g", "name"],
  ]);
});

// A postfix `?` (`int?`) is an operator, and `??` stays one token.
test("postfix ? and ??", () => {
  const spans = tokenizeNql("int? ?? x").filter((s) => s.token === "operator");
  assert.deepEqual(spans.map((s) => s.text), ["?", "??"]);
});

// The target of a cast is coloured as a type: its name, the names inside a
// call such as `list(...)`, and a trailing `?` is an operator or part of the
// type's token; `::` and `::?` are one operator token each.
const castCases = [
  ["x::float", [["::", "operator"], ["float", "castType"]]],
  ["x::?float", [["::?", "operator"], ["float", "castType"]]],
  ["x::float?", [["::", "operator"], ["float?", "castType"]]],
  ["x::list(int)", [["::", "operator"], ["list", "castType"], ["(", "bracket"], ["int", "castType"], [")", "bracket"]]],
  [
    "x::?list(list(int?))?",
    [["::?", "operator"], ["list", "castType"], ["(", "bracket"], ["list", "castType"], ["(", "bracket"], ["int?", "castType"], [")", "bracket"], [")", "bracket"], ["?", "castType"]],
  ],
  ["x::(y) + z", [["::", "operator"], ["(", "bracket"], ["y", "castType"], [")", "bracket"], ["+", "operator"], ["z", "name"]]],
  ["x::int??0", [["::", "operator"], ["int", "castType"], ["??", "operator"], ["0", "number"]]],
  ["x::list(int)?", [["::", "operator"], ["list", "castType"], ["(", "bracket"], ["int", "castType"], [")", "bracket"], ["?", "castType"]]],
  ["x::list(int)??0", [["::", "operator"], ["list", "castType"], ["(", "bracket"], ["int", "castType"], [")", "bracket"], ["??", "operator"], ["0", "number"]]],
  ["(x::list(int))?", [["(", "bracket"], ["::", "operator"], ["list", "castType"], ["(", "bracket"], ["int", "castType"], [")", "bracket"], [")", "bracket"], ["?", "operator"]]],
  ["x::int + f(y)", [["::", "operator"], ["int", "castType"], ["+", "operator"], ["f", "call"], ["(", "bracket"], ["y", "name"], [")", "bracket"]]],
  ["x::list(int) and y", [["::", "operator"], ["list", "castType"], ["(", "bracket"], ["int", "castType"], [")", "bracket"], ["and", "keyword"], ["y", "name"]]],
];

for (const [query, expected] of castCases) {
  test(`cast target in ${JSON.stringify(query)}`, () => {
    const spans = tokenizeNql(query).filter((s) => s.token !== null && s.text !== "x");
    assert.deepEqual(spans.map((s) => [s.text, s.token]), expected);
  });
}
