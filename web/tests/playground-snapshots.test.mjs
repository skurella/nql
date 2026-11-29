/**
 * Snapshots of what the playground shows for every query on the site and in
 * python/tests/queries.py: the text plan, the plan graph with its source spans,
 * the result and its type, the hover types and errors, as the playground's own
 * bridge (`compilerBridge`) returns them. Also the schema panel of each catalog.
 * Site queries run on the sample catalog; python/tests/queries.py on
 * python/tests/catalog.py, and its `OPTIONAL_` lists on
 * python/tests/optional_catalog.py, as the Python tests run them.
 *
 * A change to what a query plans, returns or types shows up as a diff of
 * tests/playground-snapshots.test.mjs.snapshot. After an intended change,
 * rewrite the snapshots with `npm run test:update-snapshots` and review the diff.
 * Update without `--test-name-pattern`: node:test rewrites the whole file with
 * only the tests that ran.
 *
 * Run with `npm test` (Node 22.18+, for .ts imports and snapshots).
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { checkQueryIn, compilerBridge, runQueryIn } from "../lib/nqlCompilerClient.ts";
import { fitsType } from "../lib/resultLayout.ts";
import { resultJson } from "../lib/resultJson.ts";
import { loadWithBridge } from "../scripts/nqlNode.mjs";
import { siteQueries } from "./siteQueries.mjs";
import { snapshotEntries } from "./snapshotEntries.mjs";

const repoDir = join(dirname(fileURLToPath(import.meta.url)), "../..");
const corpusDir = "/home/pyodide/corpus";
const snapshots = snapshotEntries(import.meta.url);

// Loaded before the tests are declared, so the corpus lists are tests of their
// own that `--test-name-pattern` can pick out.
const pyodide = await loadWithBridge(compilerBridge);

// The corpus and its catalog import nothing but `nql`.
pyodide.FS.mkdirTree(corpusDir);
for (const [file, module] of [
  ["catalog.py", "corpus_catalog"],
  ["optional_catalog.py", "corpus_optional_catalog"],
  ["queries.py", "corpus_queries"],
]) {
  pyodide.FS.writeFile(`${corpusDir}/${module}.py`, readFileSync(join(repoDir, "python/tests", file), "utf8"));
}

// The bridge's functions read its global `catalog`; each test picks one.
pyodide.runPython(`
sys.path.insert(0, "${corpusDir}")
import corpus_queries
from corpus_catalog import build_catalog_alignments, build_test_catalog
from corpus_optional_catalog import build_optional_catalog

catalogs = {
    "sample": catalog,
    "corpus": build_test_catalog(build_catalog_alignments()),
    "optional": build_optional_catalog(),
}
`);

// Every upper-case list; an equivalence list's tuples contribute each query once.
const corpusLists = toJs(pyodide.runPython(`
def corpus_list(entries):
    queries = []
    for entry in entries:
        for query in entry if isinstance(entry, tuple) else (entry,):
            if query not in queries:
                queries.append(query)
    return queries

[[name, corpus_list(entries)] for name, entries in vars(corpus_queries).items() if name.isupper()]
`));

// The site's queries all run; these show how each kind of error does not on the sample catalog.
const ERROR_QUERIES = [
  "{x: 1",
  "customers.{\n  name,\n  nope\n}",
  "{x: 1}.{a: y}",
  "1 // 0",
];

for (const [file, queries] of Object.entries(siteQueries)) {
  snapshots.test(`site: ${file}`, (t) => {
    useCatalog("sample");
    snapshot(t, queries.map(describeQuery));
  });
}

snapshots.test("errors", (t) => {
  useCatalog("sample");
  snapshot(t, ERROR_QUERIES.map(describeQuery));
});

// The `OPTIONAL_` lists run on python/tests/optional_catalog.py, as the
// Python tests run them; the others on python/tests/catalog.py.
snapshots.describe("python/tests/queries.py", () => {
  for (const [name, queries] of corpusLists) {
    snapshots.test(name, (t) => {
      useCatalog(name.startsWith("OPTIONAL_") ? "optional" : "corpus");
      snapshot(t, queries.map(describeQuery));
    });
  }
});

for (const name of ["sample", "corpus"]) {
  snapshots.test(`schema panel: ${name} catalog`, (t) => {
    useCatalog(name);
    const proxy = pyodide.runPython("describe_schema()");
    assert.notEqual(proxy, undefined, "describe_schema() failed");
    snapshot(t, [toJs(proxy).map(typeTree).join("\n")]);
  });
}

snapshots.testNoStaleEntries();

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

/** Writes the blocks as is, not JSON-escaped, so the snapshot file diffs line by line. */
function snapshot(t, blocks) {
  t.assert.snapshot(`\n${blocks.join("\n\n")}\n`, { serializers: [(value) => value] });
}

// The rendering. Python's None arrives as `undefined`, except in a run's
// result, where `runQueryIn` makes it `null`; and a key the bridge
// leaves out is absent: optional facts are printed only when their key is there.

/** What the Run button and the check while typing show for a query. */
function describeQuery(query) {
  const run = runQueryIn(pyodide, query);
  const check = checkQueryIn(pyodide, query);
  const lines = [`query ${JSON.stringify(query)}`];

  // The run: its plan, graph, result type and result, or its error.
  if (run.ok) {
    const { ok, result, plan, plan_graph, result_type, ...rest } = run;
    lines.push("plan", ...indent(plan.trimEnd().split("\n")));
    lines.push(...planGraph(plan_graph));
    lines.push(`result type ${result_type === undefined ? "(none)" : typeTree(result_type)}`);
    lines.push(`result ${showValue(result)}`);
    // The Result tab draws a grid only for a result that fits its type.
    if (result_type !== undefined) assert.ok(fitsType(result, result_type), `${query}: the result does not fit its type`);
    lines.push(...otherLines(rest));
  } else {
    const { ok, error, ...rest } = run;
    lines.push(...queryError("error", error), ...otherLines(rest));
  }

  // The check while typing: its error, unless it is the run's, and the hover types.
  // `checkQueryIn` keeps only `error` and `spans`, as the playground does.
  const { error, spans } = check;
  if (error !== null && !run.ok && showValue(error) === showValue(run.error)) {
    lines.push("check error: the run's error");
  } else if (error !== null) {
    lines.push(...queryError("check error", error));
  }
  if (spans === null) {
    lines.push("hover (none)");
  } else {
    const hovers = spans.map(({ start, end, type_tree, ...spanRest }) => `${start}-${end} ${typeTree(type_tree)}${otherSuffix(spanRest)}`);
    lines.push("hover", ...indent(hovers));
  }
  return lines.join("\n");
}

function queryError(label, { kind, message, span, snippet, ...rest }) {
  const lines = [`${label} ${kind} at ${spanText(span)}: ${JSON.stringify(message)}${otherSuffix(rest)}`];
  if (snippet !== undefined) lines.push(...indent(snippet.split("\n")));
  return lines;
}

function planGraph(graph) {
  if (graph === undefined) return ["graph (none)"];
  const { root, nodes, edges, ...rest } = graph;
  const lines = [`graph root %${root}${otherSuffix(rest)}`];
  for (const node of nodes) {
    const { id, kind, detail, type, alignments, zip_depth, type_tree, span, ...nodeRest } = node;
    const parts = ["detail" in node ? `%${id} ${kind} ${showValue(detail)}` : `%${id} ${kind}`, `: ${type}`];
    if (alignments.length > 0) parts.push(`alignments (${alignments.join(", ")})`);
    if ("zip_depth" in node) parts.push(`zip_depth ${showValue(zip_depth)}`);
    if ("span" in node) parts.push(`span ${spanText(span)}`);
    parts.push(`tree ${typeTree(type_tree)}`);
    lines.push(`  ${parts.join("  ")}${otherSuffix(nodeRest)}`);
  }
  for (const edge of edges) {
    const { source, target, role, shape, ...edgeRest } = edge;
    const shapeText = "shape" in edge ? ` shape=${showValue(shape)}` : "";
    lines.push(`  %${source} -> %${target} ${role}${shapeText}${otherSuffix(edgeRest)}`);
  }
  return lines;
}

/** A type tree on one line: `name: type?@(A, B?){field, …}`, `?` where a value may be null. */
function typeTree(tree) {
  const { name, type, optional, axes, fields, ...rest } = tree;
  let text = (name === "" ? type : `${name}: ${type}`) + (optional ? "?" : "");
  if (axes.length > 0) text += `@(${axes.map((axis) => axis.alignment + (axis.optional ? "?" : "")).join(", ")})`;
  if ("fields" in tree) text += `{${fields.map(typeTree).join(", ")}}`;
  return text + otherSuffix(rest);
}

function spanText(span) {
  return span === undefined ? "(none)" : `${span.start}-${span.end}`;
}

/** Keys the rendering does not know, so a new fact in the bridge's output shows up instead of being dropped. */
function otherText(rest) {
  return `other ${Object.keys(rest).map((key) => `${key}=${showValue(rest[key])}`).join(" ")}`;
}

function otherLines(rest) {
  return Object.keys(rest).length === 0 ? [] : [otherText(rest)];
}

function otherSuffix(rest) {
  return Object.keys(rest).length === 0 ? "" : ` ${otherText(rest)}`;
}

/** Any value converted from Python, `undefined` (None) and bigints included. */
function showValue(value) {
  return value === undefined ? "undefined" : resultJson(value);
}

function indent(lines) {
  return lines.map((line) => `  ${line}`);
}
