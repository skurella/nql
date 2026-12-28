/**
 * Checks which errors the check while typing marks: a parse error at the
 * caret usually only means the user has not finished typing there; and
 * which error the editor marks, the run's or the check's.
 *
 * Run with `npm test` (Node 22.18+, for .ts imports).
 */

import assert from "node:assert/strict";
import { test } from "node:test";

import { markedError, shownWhileTyping } from "../lib/errorMarking.ts";

/** `query` with the caret at `|`; the error spans [start, end). */
function shown(withCaret, kind, start, end = start) {
  const caret = [...withCaret].indexOf("|");
  const query = withCaret.replace("|", "");
  return shownWhileTyping({ query, error: { kind, message: "", span: { start, end }, snippet: null } }, caret);
}

test("a parse error at the caret is not marked", () => {
  assert.equal(shown("{x: 1|", "parse", 5), false);
  // Before an auto-inserted closing bracket.
  assert.equal(shown("customers->{n: |}", "parse", 15, 16), false);
  assert.equal(shown("customers->{name, email: |, id}", "parse", 25, 26), false);
  // Only whitespace between, on either side.
  assert.equal(shown("{x: |\n}", "parse", 5, 6), false);
  assert.equal(shown("{x: \n|", "parse", 3), false);
  // Comments count as whitespace: typing one after unfinished code, or
  // into an empty editor.
  assert.equal(shown("customers->{name,\n  -- todo|", "parse", 17), false);
  assert.equal(shown("-- |", "parse", 0), false);
  // Spans count code points: "😀" is one.
  assert.equal(shown('{e: "😀", x: |}', "parse", 12, 13), false);
});

test("a parse error away from the caret is marked", () => {
  assert.ok(shown("{x: 1)|}", "parse", 5, 6));
  assert.ok(shown("{x: 1 2|}", "parse", 6, 7));
  assert.ok(shown('{e: "😀" 1}|', "parse", 9, 10));
  assert.ok(shown("|{x: 1", "parse", 5));
  assert.ok(shown("{x: 1 -- note\n2|", "parse", 14, 15));
  // A missing comma: the token after the caret is not a closing bracket.
  assert.ok(shown("customers->{name| email}", "parse", 17, 22));
});

test("an annotation error is marked, even at the caret", () => {
  assert.ok(shown("{x: 1}.{a: y|}", "annotation", 11, 12));
});

test("the run's error is marked while the text is the query that ran", () => {
  const error = (kind) => ({ kind, message: "", span: { start: 5, end: 5 }, snippet: null });
  const run = { query: "{x: 1", error: error("parse") };
  const check = { query: "{x: 1", error: error("parse") };
  // The check leaves out the error at the caret; the run marks it.
  assert.equal(markedError(run, check, "{x: 1", 5), run);
  assert.equal(markedError(null, check, "{x: 1", 5), null);
  // Once the text has changed, the check's error for it applies, here away from the caret.
  const later = { query: "{x: 1 ", error: error("parse") };
  assert.equal(markedError(run, later, "{x: 1 ", 0), later);
});
