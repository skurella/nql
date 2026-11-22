/**
 * The NQL interpreter in Node, through Pyodide, over the sample catalog: the
 * same staged Python runtime the playground runs (from stage-assets).
 * Used by scripts/tour-results.mjs and the tests in tests/.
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
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter
from nql.planner.parser import Parser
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
    return {"result": json.loads(json.dumps(result)), "type": describe_type("", result_type, formatter), "spans": spans}


def describe_sample_schema():
    return describe_schema(catalog)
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
  // As the playground converts (lib/nqlCompilerClient.ts): an int with
  // |n| >= 2^53 - 1 arrives as a `bigint`, None as `undefined`.
  const toJs = (proxy) => {
    try {
      return proxy.toJs({ dict_converter: Object.fromEntries });
    } finally {
      proxy.destroy();
    }
  };
  return {
    /** Runs a query, discarding the result. */
    run: (query) => void call("run_query", query),
    /** A query's result, result type and hover spans. */
    describe: (query) => toJs(call("describe_query", query)),
    /** The sample catalog as the schema panel shows it. */
    schema: () => toJs(pyodide.runPython("describe_sample_schema()")),
  };
}
