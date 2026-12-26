/**
 * DOM snapshots of the result grid, the Columns menu and a guide page: the
 * markup each renders (on the server, with react-dom) for representative
 * results, views and sample pages, compared with tests/dom-snapshots.test.mjs.snapshot. A change to how
 * these render shows up as a diff of that file.
 *
 * After an intended change, rewrite the snapshots with
 * `npm run test:update-snapshots` and review the diff.
 *
 * Run with `npm test` (Node 22.18+, for .ts imports and snapshots).
 */

import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { after, before } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";

import { build } from "esbuild";

import { emptyView } from "../lib/resultLayout.ts";
import { buildGuide } from "../scripts/guide/build.mjs";
import { loadNql } from "../scripts/nqlNode.mjs";
import { snapshotEntries } from "./snapshotEntries.mjs";

const webDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const dir = mkdtempSync(join(tmpdir(), "dom-snapshots-"));
const snapshots = snapshotEntries(import.meta.url);
let nql;
let render;

// The components and React in one CommonJS bundle: react-dom/server is
// CommonJS and requires Node built-ins, which an ESM bundle cannot.
const ENTRY = `
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { DocsMenu, GuideArticle } from "@/components/GuideView";
import ResultGrid, { ColumnMenu } from "@/components/ResultGrid";

export const renderGrid = (props) => renderToStaticMarkup(createElement(ResultGrid, props));
export const renderPage = (props) => renderToStaticMarkup(createElement(GuideArticle, props));
export const renderDocsMenu = (props) => renderToStaticMarkup(createElement(DocsMenu, props));
export const renderMenu = (props) => renderToStaticMarkup(createElement(ColumnMenu, { id: "menu", onViewChange: () => {}, ...props }));
`;

before(async () => {
  const outfile = join(dir, "components.cjs");
  await build({
    stdin: { contents: ENTRY, resolveDir: webDir, loader: "tsx" },
    bundle: true,
    format: "cjs",
    platform: "node",
    jsx: "automatic",
    define: { "process.env.NODE_ENV": '"production"' },
    outfile,
    logLevel: "error",
  });
  render = (await import(pathToFileURL(outfile).href)).default;
  nql = await loadNql();
});
after(() => rmSync(dir, { recursive: true, force: true }));

/** A view with the given paths hidden, folded or pinned. */
function view({ hidden = [], folded = [], pinned = [] } = {}) {
  const v = emptyView();
  for (const path of hidden) v.hidden.add(path);
  for (const path of folded) v.folded.add(path);
  for (const path of pinned) v.pinned.add(path);
  return v;
}

const GRID_CASES = [
  ["1 + 2"],
  ['{answer: 6 * 7, name: "x", ok: true, price: 79.0}'],
  ["{big: 9007199254740993}"],
  ["customers.{name, email}"],
  ['customers[country = "XX"].name'],
  ["customers.{name, orders.{created, items.{name, quantity}}}"],
  ["customers.{name, orders}", "orders folded", view({ folded: ["orders"] })],
  ["customers.{name, orders}", "orders hidden", view({ hidden: ["orders"] })],
  ["customers.{name, orders}", "name pinned", view({ pinned: ["name"] })],
  ["flatten(customers.orders.items).{name, price}"],
];

for (const [query, viewName, gridView] of GRID_CASES) {
  snapshots.test(`grid: ${query}${viewName ? ` (${viewName})` : ""}`, (t) => {
    const { result, type } = nql.describe(query);
    snapshot(t, render.renderGrid({ value: result, type, view: gridView, onViewChange: gridView && (() => {}) }));
  });
}

const MENU_VIEWS = [
  ["default", view()],
  ["orders folded", view({ folded: ["orders"] })],
  ["orders hidden", view({ hidden: ["orders"] })],
  ["name pinned", view({ pinned: ["name"] })],
];

for (const [viewName, menuView] of MENU_VIEWS) {
  snapshots.test(`columns menu: customers.{name, orders} (${viewName})`, (t) => {
    const { type } = nql.describe("customers.{name, orders}");
    snapshot(t, render.renderMenu({ type, view: menuView }));
  });
}

const guide = buildGuide(join(webDir, "tests/fixtures/guide"));

snapshots.test("guide page: docs/elements", (t) => {
  snapshot(t, render.renderPage({ kind: "docs", pages: guide.docs, page: guide.docs[0] }));
});

snapshots.test("guide menu: docs", (t) => {
  snapshot(t, render.renderDocsMenu({ pages: guide.docs, current: "elements", contents: true }));
});

snapshots.testNoStaleEntries();

/** Compares the markup, one tag per line, with the stored snapshot. */
function snapshot(t, markup) {
  // An icon's path data says nothing about the layout.
  const shown = markup.replace(/ d="[^"]*"/g, ' d="..."');
  // Written as is, not JSON-escaped, so the snapshot file diffs line by line.
  t.assert.snapshot(indent(shown), { serializers: [(value) => value] });
}

const VOID = new Set(["input", "br", "img", "hr", "meta", "link"]);

/** Markup laid out one element per line; an element holding only text stays on one line. */
function indent(markup) {
  const tokens = markup.match(/<[^>]+>|[^<]+/g) ?? [];
  const lines = [];
  let depth = 0;
  for (let i = 0; i < tokens.length; i++) {
    const token = tokens[i];
    const pad = "  ".repeat(depth);
    if (token.startsWith("</")) {
      depth -= 1;
      lines.push("  ".repeat(depth) + token);
    } else if (!token.startsWith("<")) {
      lines.push(pad + token);
    } else if (token.endsWith("/>") || VOID.has(token.match(/^<([a-zA-Z0-9]+)/)[1])) {
      lines.push(pad + token);
    } else if (tokens[i + 1] !== undefined && !tokens[i + 1].startsWith("<") && tokens[i + 2]?.startsWith("</")) {
      lines.push(pad + token + tokens[i + 1] + tokens[i + 2]);
      i += 2;
    } else if (tokens[i + 1]?.startsWith("</")) {
      lines.push(pad + token + tokens[i + 1]);
      i += 1;
    } else {
      lines.push(pad + token);
      depth += 1;
    }
  }
  return lines.join("\n");
}
