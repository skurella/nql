/**
 * What the playground shows for a query, as the text a snapshot holds: the
 * text plan, the plan graph with its source spans, the result type and result,
 * the hover types and errors, from what a bridge (`{run, check, schema}`) gives.
 *
 * The bridges differ in how they hand over an absent value: Pyodide gives
 * `undefined` for a Python None, the Rust compiler `null` and leaves out an
 * absent fact's key. The rendering treats `null` and `undefined` alike, and
 * prints a key only when it is there.
 */

import assert from "node:assert/strict";

import { fitsType } from "../../lib/resultLayout.ts";
import { resultJson } from "../../lib/resultJson.ts";

/** What a bridge hands the Run button and the check while typing for a query: `{run, check}`. */
export function showQuery(bridge, catalog, query) {
  return { run: bridge.run(catalog, query), check: bridge.check(catalog, query) };
}

/** A query's `showQuery` as text. */
export function renderQuery(query, { run, check }) {
  const lines = [`query ${JSON.stringify(query)}`];

  // The run: its plan, graph, result type and result, or its error.
  if (run.ok) {
    const { ok, result, plan, plan_graph, result_type, ...rest } = run;
    lines.push("plan", ...indent(plan.trimEnd().split("\n")));
    lines.push(...planGraph(plan_graph));
    lines.push(`result type ${result_type == null ? "(none)" : typeTree(result_type)}`);
    lines.push(`result ${showValue(result)}`);
    // The Result tab draws a grid only for a result that fits its type.
    if (result_type != null) assert.ok(fitsType(result, result_type), `${query}: the result does not fit its type`);
    lines.push(...otherLines(rest));
  } else {
    const { ok, error, ...rest } = run;
    lines.push(...queryError("error", error), ...otherLines(rest));
  }

  // The check while typing: its error, unless it is the run's, and the hover types.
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

/** The schema panel of a catalog: its type trees, one per line. */
export function describeSchema(bridge, catalog) {
  const schema = bridge.schema(catalog);
  assert.ok(schema != null, "describe_schema() failed");
  return schema.map(typeTree).join("\n");
}

function queryError(label, { kind, message, span, snippet, ...rest }) {
  const lines = [`${label} ${kind} at ${spanText(span)}: ${JSON.stringify(message)}${otherSuffix(rest)}`];
  if (snippet != null) lines.push(...indent(snippet.split("\n")));
  return lines;
}

function planGraph(graph) {
  if (graph == null) return ["graph (none)"];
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
export function typeTree(tree) {
  const { name, type, optional, axes, fields, ...rest } = tree;
  let text = (name === "" ? type : `${name}: ${type}`) + (optional ? "?" : "");
  if (axes.length > 0) text += `@(${axes.map((axis) => axis.alignment + (axis.optional ? "?" : "")).join(", ")})`;
  if ("fields" in tree) text += `{${fields.map(typeTree).join(", ")}}`;
  return text + otherSuffix(rest);
}

function spanText(span) {
  return span == null ? "(none)" : `${span.start}-${span.end}`;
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

/** Any value a bridge hands over, `undefined` (None) and bigints included. */
function showValue(value) {
  return value === undefined ? "undefined" : resultJson(value);
}

function indent(lines) {
  return lines.map((line) => `  ${line}`);
}
