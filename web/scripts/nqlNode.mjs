/**
 * The NQL interpreter in Node, through Pyodide, over the sample catalog: the
 * same staged Python runtime the playground runs (from stage-assets).
 * Used by tests/examples.test.mjs, tests/result-json.test.mjs,
 * scripts/tour-results.mjs and scripts/explainer-traces.mjs.
 */

import { readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { loadPyodide } from "pyodide";

const webDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const stagedPythonDir = join(webDir, ".generated/python");

function mountDir(pyodide, pyPath, localPath) {
  pyodide.FS.mkdirTree(pyPath);
  for (const entry of readdirSync(localPath)) {
    const localFull = join(localPath, entry);
    const pyFull = `${pyPath}/${entry}`;
    if (statSync(localFull).isDirectory()) {
      mountDir(pyodide, pyFull, localFull);
    } else {
      pyodide.FS.writeFile(pyFull, readFileSync(localFull, "utf8"));
    }
  }
}

const BOOTSTRAP = `
import json
import sys
sys.path.insert(0, "/home/pyodide/staged-python")

from nql.exec.executor import Executor
from nql.planner.lqp_builder import Builder
from nql.planner.lqp_format import TypeFormatter
from nql.planner.parser import Parser
from nql.tooling.build_trace import build_trace
from nql.tooling.schema_display import describe_schema, describe_type
from nql.tooling.type_spans import typed_spans
from sample_catalog import make_catalog

parser = Parser()
catalog = make_catalog()


def run_query(query):
    ast = parser.parse(query)
    return Executor(catalog).execute(Builder(catalog).build(ast))


def describe_query(query):
    # The result and its type as the playground's Result tab gets them, and
    # the editor's hover types: keep in step with run_nql, describe_result_type
    # and nql_check in lib/nqlCompilerClient.ts.
    ast = parser.parse(query)
    builder = Builder(catalog)
    lqp_node = builder.build(ast)
    result_type = lqp_node.output_type
    result = Executor(catalog).execute(lqp_node)
    formatter = TypeFormatter()
    spans = [
        {"start": span.start, "end": span.end, "type_tree": describe_type("", t, formatter)}
        for span, t in typed_spans(ast, builder)
    ]
    return json.dumps({"result": result, "type": describe_type("", result_type, formatter), "spans": spans})


def trace_query(query):
    return json.dumps(build_trace(parser.parse(query), catalog))


def describe_sample_schema():
    return json.dumps(describe_schema(catalog))
`;

/** A Pyodide with the staged runtime mounted and `bridge` (Python source) run. */
export async function loadWithBridge(bridge) {
  const pyodide = await loadPyodide();
  mountDir(pyodide, "/home/pyodide/staged-python", stagedPythonDir);
  await pyodide.runPythonAsync(bridge);
  return pyodide;
}

/** Boots the interpreter. Each method throws the Python error on failure. */
export async function loadNql() {
  const pyodide = await loadWithBridge(BOOTSTRAP);
  const call = (fn, query) => {
    pyodide.globals.set("_q", query);
    return pyodide.runPython(`${fn}(_q)`);
  };
  return {
    /** Runs a query, discarding the result. */
    run: (query) => void call("run_query", query),
    /** A query's result, result type and hover spans. */
    describe: (query) => JSON.parse(call("describe_query", query)),
    /** The steps the builder takes to build a query, and the plan they build. */
    trace: (query) => JSON.parse(call("trace_query", query)),
    /** The sample catalog as the schema panel shows it. */
    schema: () => JSON.parse(pyodide.runPython("describe_sample_schema()")),
  };
}
