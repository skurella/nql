/**
 * How /api/feedback reads a request (lib/feedback.ts) and checks its
 * Turnstile token (lib/turnstile.ts), with Cloudflare's siteverify stubbed.
 *
 * Run with `npm test` (Node 22.18+, for .ts imports).
 */

import assert from "node:assert/strict";
import { test } from "node:test";

import {
  BODY_LIMIT,
  ERROR_MESSAGE_LIMIT,
  FEEDBACK_LIMIT,
  QUERY_LIMIT,
  RESULT_JSON_LIMIT,
  parseFeedbackRequest,
} from "../lib/feedback.ts";
import { verifyTurnstileToken } from "../lib/turnstile.ts";

const valid = {
  query: "{big: 9007199254740993}",
  outcome: { ok: true, result_json: '{"big":9007199254740993}' },
  feedback: "  exact  ",
  turnstile_token: "token",
  website: "",
};

const parse = (fields) => parseFeedbackRequest(JSON.stringify({ ...valid, ...fields }));

test("a valid request keeps the result JSON as sent and trims the feedback", () => {
  assert.deepEqual(parse({}), {
    kind: "feedback",
    query: valid.query,
    outcome: valid.outcome,
    feedback: "exact",
    token: "token",
  });
});

test("an error outcome keeps its kind, message and span", () => {
  const error = { kind: "parse", message: "unexpected end", span: { start: 10, end: 11 }, snippet: null };
  assert.deepEqual(parse({ outcome: { ok: false, error } }).outcome, { ok: false, error });
});

test("a result sent without its JSON is accepted", () => {
  assert.deepEqual(parse({ outcome: { ok: true, result_json: null } }).outcome, { ok: true, result_json: null });
});

test("a filled-in hidden field is a bot", () => {
  assert.deepEqual(parse({ website: "https://spam.example" }), { kind: "honeypot" });
});

test("missing or malformed fields are refused", () => {
  const cases = [
    ["not json", parseFeedbackRequest("{")],
    ["blank query", parse({ query: "  " })],
    ["blank feedback", parse({ feedback: " " })],
    ["no token", parse({ turnstile_token: "" })],
    ["result that is not JSON", parse({ outcome: { ok: true, result_json: "{" } })],
    ["unknown error kind", parse({ outcome: { ok: false, error: { kind: "other", message: "" } } })],
  ];
  for (const [name, parsed] of cases) {
    assert.equal(parsed.kind, "invalid", name);
    assert.equal(parsed.status, 400, name);
  }
});

test("fields over their limits are refused as too large", () => {
  const longError = { kind: "execution", message: "x".repeat(ERROR_MESSAGE_LIMIT + 1), span: null, snippet: null };
  const cases = [
    ["query", parse({ query: "x".repeat(QUERY_LIMIT + 1) })],
    ["feedback", parse({ feedback: "x".repeat(FEEDBACK_LIMIT + 1) })],
    ["result", parse({ outcome: { ok: true, result_json: JSON.stringify("x".repeat(RESULT_JSON_LIMIT)) } })],
    ["error message", parse({ outcome: { ok: false, error: longError } })],
    ["body", parseFeedbackRequest(" ".repeat(BODY_LIMIT + 1))],
  ];
  for (const [name, parsed] of cases) {
    assert.equal(parsed.kind, "invalid", name);
    assert.equal(parsed.status, 413, name);
  }
});

test("fields at their limits are accepted", () => {
  assert.equal(parse({ query: "x".repeat(QUERY_LIMIT), feedback: "x".repeat(FEEDBACK_LIMIT) }).kind, "feedback");
});

/** A siteverify stub answering `answer`, recording what it was sent. */
function siteverify(answer, status = 200) {
  const calls = [];
  const fetchImpl = async (url, init) => {
    calls.push({ url, form: Object.fromEntries(init.body.entries()) });
    return new Response(JSON.stringify(answer), { status });
  };
  return { calls, fetchImpl };
}

test("a token passes when siteverify says success", async () => {
  const { calls, fetchImpl } = siteverify({ success: true });
  assert.equal(await verifyTurnstileToken("secret", "token", "203.0.113.7", fetchImpl), true);
  assert.deepEqual(calls, [{
    url: "https://challenges.cloudflare.com/turnstile/v0/siteverify",
    form: { secret: "secret", response: "token", remoteip: "203.0.113.7" },
  }]);
});

test("a token fails when siteverify says no success", async () => {
  const { fetchImpl } = siteverify({ success: false, "error-codes": ["invalid-input-response"] });
  assert.equal(await verifyTurnstileToken("secret", "token", undefined, fetchImpl), false);
});

test("a siteverify HTTP error is raised", async () => {
  const { fetchImpl } = siteverify({}, 500);
  await assert.rejects(verifyTurnstileToken("secret", "token", undefined, fetchImpl), /HTTP 500/);
});
