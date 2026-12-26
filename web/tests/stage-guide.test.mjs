/**
 * scripts/guide/build.mjs, which turns the guide's Markdown into the data of the
 * Docs and Tutorials pages, on the sample pages of tests/fixtures/guide and on
 * small broken ones.
 */

import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { describe, test } from "node:test";
import { fileURLToPath } from "node:url";

import { buildGuide } from "../scripts/guide/build.mjs";

const webDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const guide = buildGuide(join(webDir, "tests/fixtures/guide"));
const sample = guide.docs.find((page) => page.slug === "elements");

const ofKind = (kind) => sample.blocks.filter((block) => block.kind === kind);
const text = (tokens) => tokens.map(([part]) => part).join("");

/** Every inline of the blocks, however deep. */
function inlines(value, found = []) {
  if (Array.isArray(value)) for (const item of value) inlines(item, found);
  else if (typeof value === "object" && value !== null) {
    found.push(value);
    for (const item of Object.values(value)) inlines(item, found);
  }
  return found;
}

test("pages come by section and order, without the leading title heading", () => {
  assert.deepEqual(guide.docs.map((page) => [page.slug, page.section]), [["elements", "Samples"], ["second-page", "More samples"]]);
  assert.deepEqual(guide.tutorials.map((page) => page.slug), ["first-steps", "next-steps"]);
  assert.equal(sample.blocks[0].kind, "paragraph");
});

test("headings get GitHub's anchors", () => {
  assert.deepEqual(sample.headings.map((h) => [h.depth, h.id]), [
    [2, "lists"], [2, "tables"], [2, "notes"], [2, "commands"], [2, "code"], [3, "a-third-level-heading"],
  ]);
});

test("each block element", () => {
  const [unordered, ordered] = ofKind("list");
  assert.equal(unordered.items.length, 3);
  assert.equal(unordered.items[1].at(-1).kind, "list");
  assert.equal(ordered.ordered, true);
  const [table] = ofKind("table");
  assert.deepEqual(table.align, ["left", "center", "right"]);
  assert.equal(table.rows.length, 3);
  assert.equal(ofKind("quote")[0].children.length, 2);
  assert.equal(ofKind("rule").length, 1);
  assert.deepEqual(ofKind("code").map((block) => block.lang), ["nql", "nql", "rust", "yaml", "json", "sql", "sh", "text"]);
});

test("each inline element, with links leading to the site or GitHub", () => {
  const found = inlines(sample.blocks);
  for (const kind of ["code", "em", "strong"]) assert.ok(found.some((inline) => inline.kind === kind), kind);
  const links = new Set(found.filter((inline) => inline.kind === "link").map((inline) => inline.href));
  assert.deepEqual([...links], [
    "/docs/second-page",
    "/docs/second-page#a-second-heading",
    "/tutorials/first-steps",
    "#tables",
    "https://github.com/skurella/nql/blob/main/rust/guide/README.md",
    "https://example.com/",
  ]);
});

test("code highlighting keeps the text, and only `nql playground` links to the playground", () => {
  const [linked, shown, rust, , json] = ofKind("code");
  assert.equal(linked.playground, "customers.{name, spent: sum(orders.items.price)}");
  assert.equal(text(linked.tokens), linked.playground);
  assert.equal(shown.playground, null);
  // Hidden doc-test lines are not shown.
  assert.ok(text(rust.tokens).startsWith("use nql_rust::Nql;"));
  for (const [token, name] of [["struct", "nql-keyword"], ["Customer", "nql-castType"]]) {
    assert.ok(rust.tokens.some(([part, found]) => part === token && found === name), token);
  }
  assert.ok(json.tokens.some(([part, found]) => part === '"name"' && found === "nql-fieldDef"));
});

test("console blocks split into commands and output, with the query highlighted", () => {
  const [first, wide] = ofKind("console");
  assert.equal(first.commands.length, 2);
  assert.equal(first.commands[0].command, "nq 'customers.{name, orders: count(orders)}' shop.json");
  assert.match(first.commands[1].output, /^name {4}total\nAlice/);
  assert.ok(first.commands[0].tokens.some(([part, name]) => part === "count" && name === "nql-call"));
  for (const { command, tokens } of [...first.commands, ...wide.commands]) assert.equal(text(tokens), command);
  // The quoted query goes over several lines, and is one command.
  assert.equal(wide.commands.length, 1);
  assert.equal(wide.commands[0].command.split("\n").length, 5);
  assert.match(wide.commands[0].output, /\n\.\.\.$/);
});

describe("broken pages fail the staging", () => {
  const page = (body, frontmatter = "title: A\nsummary: B\norder: 1") => `---\n${frontmatter}\n---\n\n${body}\n`;

  function build(t, files) {
    const dir = mkdtempSync(join(tmpdir(), "guide-"));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    for (const [name, source] of Object.entries(files)) {
      mkdirSync(dirname(join(dir, name)), { recursive: true });
      writeFileSync(join(dir, name), source);
    }
    return buildGuide(dir);
  }

  const cases = [
    ["a link to no file", page("[x](missing.md)"), /broken link missing\.md: no such file/],
    ["a link to no anchor", page("[x](#nowhere)"), /no heading with the anchor #nowhere/],
    ["a link with another scheme", page("[x](javascript:alert(1))"), /only http, https and mailto/],
    ["no frontmatter", "Text.\n", /no frontmatter/],
    ["a missing key", page("Text.", "title: A\norder: 1"), /frontmatter has no `summary`/],
    ["an empty title", page("Text.", 'title: ""\nsummary: B\norder: 1'), /`title` is empty/],
    ["an order that is no number", page("Text.", "title: A\nsummary: B\norder: first"), /`order` is not a whole number/],
    ["an unknown key", page("Text.", "title: A\nsummary: B\norder: 1\nsecton: C"), /unknown frontmatter key `secton`/],
    ["HTML", page("<div>x</div>"), /HTML is not supported/],
    ["an image", page("![x](x.png)"), /unsupported Markdown: image/],
    ["an unknown language", page("```cobol\nx\n```"), /unknown code block language: cobol/],
    ["an unknown flag", page("```nql playgorund\nx\n```"), /unknown flag on a nql block: playgorund/],
    ["a command that does not end", page("```console\n$ nq 'x\n```"), /a console command does not end/],
  ];
  for (const [name, source, expected] of cases) {
    test(name, (t) => {
      assert.throws(() => build(t, { "docs/a.md": source }), expected);
    });
  }

  test("every problem is reported at once", (t) => {
    assert.throws(() => build(t, { "docs/a.md": page("[x](b.md)"), "tutorials/c.md": page("[y](d.md)") }), /2 problem\(s\)/);
  });

  test("comments are dropped, and no pages is no problem", (t) => {
    assert.deepEqual(build(t, { "docs/a.md": page("<!-- note -->") }).docs[0].blocks, []);
    assert.deepEqual(build(t, {}), { docs: [], tutorials: [] });
  });
});

test("the real guide builds", () => {
  buildGuide(join(webDir, "..", "rust", "guide"));
});
