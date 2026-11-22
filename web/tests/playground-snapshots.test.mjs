/**
 * Snapshots of what the playground shows for every query on the site and in
 * python/tests/queries.py: the text plan, the plan graph with its source spans,
 * the result and its type, the hover types and errors, as the playground's own
 * bridge (`compilerBridge`) returns them. Also the schema panel of each catalog.
 * Site queries run on the sample catalog; python/tests/queries.py on
 * python/tests/catalog.py, as the Python tests run them.
 *
 * A change to what a query plans, returns or types shows up as a diff of
 * tests/playground-snapshots.test.mjs.snapshot. After an intended change,
 * rewrite the snapshots with `npm run test:update-snapshots` and review the diff.
 *
 * Run with `npm test` (Node 22.18+, for .ts imports and snapshots).
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { before, test } from "node:test";
import { fileURLToPath } from "node:url";

import { checkQueryIn, compilerBridge, runQueryIn } from "../lib/nqlCompilerClient.ts";
import { resultJson } from "../lib/resultJson.ts";
import { loadWithBridge } from "../scripts/nqlNode.mjs";
import { siteQueries } from "./siteQueries.mjs";

const repoDir = join(dirname(fileURLToPath(import.meta.url)), "../..");
const corpusDir = "/home/pyodide/corpus";

let pyodide;
let corpusLists;

before(async () => {
  pyodide = await loadWithBridge(compilerBridge);
  // The corpus and its catalog import nothing but `nql`.
  pyodide.FS.mkdirTree(corpusDir);
  for (const [file, module] of [["catalog.py", "corpus_catalog"], ["queries.py", "corpus_queries"]]) {
    pyodide.FS.writeFile(`${corpusDir}/${module}.py`, readFileSync(join(repoDir, "python/tests", file), "utf8"));
  }
  // The bridge's functions read its global `catalog`; each test picks one.
  pyodide.runPython(`
sys.path.insert(0, "${corpusDir}")
import corpus_queries
from corpus_catalog import build_catalog_alignments, build_test_catalog

catalogs = {"sample": catalog, "corpus": build_test_catalog(build_catalog_alignments())}
`);
  // Every upper-case list; an equivalence list's tuples contribute each query once.
  corpusLists = toJs(pyodide.runPython(`
def corpus_list(entries):
    queries = []
    for entry in entries:
        for query in entry if isinstance(entry, tuple) else (entry,):
            if query not in queries:
                queries.append(query)
    return queries

[[name, corpus_list(entries)] for name, entries in vars(corpus_queries).items() if name.isupper()]
`));
});

function useCatalog(name) {
  pyodide.runPython(`catalog = catalogs[${JSON.stringify(name)}]`);
}

function toJs(proxy) {
  try {
    return proxy.toJs({ dict_converter: Object.fromEntries });
  } finally {
    proxy.destroy();
  }
}

for (const [file, queries] of Object.entries(siteQueries)) {
  test(`site: ${file}`, (t) => {
    useCatalog("sample");
    snapshot(t, queries.map(describeQuery));
  });
}

// The site's queries and the corpus all run; these show how each kind of error does not.
const ERROR_QUERIES = [
  "{x: 1",
  "customers.{\n  name,\n  nope\n}",
  "{x: 1}.{a: y}",
  "1 // 0",
];

test("errors", (t) => {
  useCatalog("sample");
  snapshot(t, ERROR_QUERIES.map(describeQuery));
});

test("python/tests/queries.py", async (t) => {
  for (const [name, queries] of corpusLists) {
    await t.test(name, (t) => {
      useCatalog("corpus");
      snapshot(t, queries.map(describeQuery));
    });
  }
});

for (const name of ["sample", "corpus"]) {
  test(`schema panel: ${name} catalog`, (t) => {
    useCatalog(name);
    const proxy = pyodide.runPython("describe_schema()");
    assert.notEqual(proxy, undefined, "describe_schema() failed");
    snapshot(t, [toJs(proxy).map((entry) => typeTree(entry)).join("\n")]);
  });
}

/** Writes the blocks as is, not JSON-escaped, so the snapshot file diffs line by line. */
function snapshot(t, blocks) {
  t.assert.snapshot(`\n${blocks.join("\n\n")}\n`, { serializers: [(value) => value] });
}

/** What the Run button and the check while typing show for a query. */
function describeQuery(query) {
  const run = runQueryIn(pyodide, query);
  const check = checkQueryIn(pyodide, query);
  const lines = [`query ${JSON.stringify(query)}`];
  if (run.ok) {
    const { ok, result, plan, plan_graph, result_type, ...rest } = run;
    lines.push("plan", ...indent(plan.trimEnd().split("\n")));
    lines.push(...planGraph(plan_graph));
    lines.push(`result type ${result_type === undefined ? "(none)" : typeTree(result_type)}`);
    lines.push(`result ${resultJson(result)}`);
    lines.push(...others(rest));
  } else {
    const { ok, error, ...rest } = run;
    lines.push(...queryError("error", error), ...others(rest));
  }
  const { error, spans, ...rest } = check;
  if (error !== null && run.ok === false && same(error, run.error)) {
    lines.push("check error: the run's error");
  } else if (error !== null) {
    lines.push(...queryError("check error", error));
  }
  if (spans === null) {
    lines.push("hover (none)");
  } else {
    lines.push("hover", ...indent(spans.map(({ start, end, type_tree, ...span }) => `${start}-${end} ${typeTree(type_tree)}${others(span, " ")}`)));
  }
  lines.push(...others(rest));
  return lines.join("\n");
}

function queryError(label, { kind, message, span, snippet, ...rest }) {
  const lines = [`${label} ${kind} at ${spanText(span)}: ${JSON.stringify(message)}${others(rest, " ")}`];
  // None arrives as undefined.
  if (snippet !== undefined && snippet !== null) lines.push(...indent(snippet.split("\n")));
  return lines;
}

function planGraph(graph) {
  if (graph === undefined) return ["graph (none)"];
  const { root, nodes, edges, ...rest } = graph;
  const lines = [`graph root %${root}${others(rest, " ")}`];
  for (const { id, kind, detail, type, alignments, zip_depth, type_tree, span, ...node } of nodes) {
    const parts = [`%${id} ${kind}${detail === undefined ? "" : ` ${JSON.stringify(detail)}`}`];
    parts.push(`: ${type}`, `alignments (${alignments.join(", ")})`);
    if (zip_depth !== undefined) parts.push(`zip_depth ${zip_depth}`);
    parts.push(`span ${spanText(span)}`, `tree ${typeTree(type_tree)}`);
    lines.push(`  ${parts.join("  ")}${others(node, " ")}`);
  }
  for (const { source, target, role, shape, ...edge } of edges) {
    lines.push(`  %${source} -> %${target} ${role}${shape === undefined ? "" : ` shape=${shape}`}${others(edge, " ")}`);
  }
  return lines;
}

/** A type tree on one line: `name: type@(A, B){field, …}`. */
function typeTree({ name, type, alignments, fields, ...rest }) {
  let text = name === "" ? type : `${name}: ${type}`;
  if (alignments.length > 0) text += `@(${alignments.join(", ")})`;
  if (fields !== undefined) text += `{${fields.map(typeTree).join(", ")}}`;
  return text + others(rest, " ");
}

function spanText(span) {
  return span === null || span === undefined ? "(none)" : `${span.start}-${span.end}`;
}

/**
 * Keys the rendering does not know, so a new fact in the bridge's output shows
 * up in the snapshot instead of being dropped: a list of lines, or one string
 * appended after `separator` when one is given.
 */
function others(rest, separator) {
  const keys = Object.keys(rest);
  if (keys.length === 0) return separator === undefined ? [] : "";
  const text = `other ${keys.map((key) => `${key}=${showValue(rest[key])}`).join(" ")}`;
  return separator === undefined ? [text] : separator + text;
}

/** Any value converted from Python, `undefined` (None) and bigints included. */
function showValue(value) {
  return value === undefined ? "undefined" : resultJson(value);
}

function same(a, b) {
  return showValue(a) === showValue(b);
}

function indent(lines) {
  return lines.map((line) => `  ${line}`);
}
