/**
 * The Python implementation behind the playground's interface, through
 * Pyodide, for the tests that compare it with the Rust compiler. Test-only:
 * the site runs the Rust compiler (lib/nqlCompilerClient.ts). Needs the staged
 * Python runtime (scripts/stage-test-assets.mjs).
 *
 * `loadPyodideBridge()` gives `{run(catalog, query), check(catalog, query),
 * schema(catalog)}`, the interface tests/support/wasmBridge.mjs gives too.
 * A catalog is named: `sample`, one of python/tests/catalogs.py's, or the name of
 * a family or equivalence list of python/tests/queries.py (the catalog its
 * tests run on).
 */

import { readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { loadPyodide } from "pyodide";

const webDir = join(dirname(fileURLToPath(import.meta.url)), "../..");
const repoDir = join(webDir, "..");
const stagedPythonDir = join(webDir, ".generated/python");
const corpusDir = "/home/pyodide/corpus";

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

/** A Pyodide with the staged runtime mounted and `bridge` (Python source) run. */
export async function loadWithBridge(bridge) {
  const pyodide = await loadPyodide();
  mountDir(pyodide, "/home/pyodide/staged-python", stagedPythonDir);
  await pyodide.runPythonAsync(bridge);
  return pyodide;
}

/**
 * Runs a query in a Pyodide that has loaded `compilerBridge`. An int with
 * |n| >= 2^53 arrives as a `bigint`, and a null in the result as `null`.
 */
export function runQueryIn(pyodide, query) {
  pyodide.globals.set("query_source", query);
  const proxy = pyodide.runPython("run_nql(query_source)");
  try {
    const response = proxy.toJs({ dict_converter: Object.fromEntries });
    return response.ok ? { ...response, result: nullForNone(response.result) } : response;
  } finally {
    proxy.destroy?.();
  }
}

/** A converted Python value with each None, which Pyodide hands over as `undefined`, as `null`. */
export function nullForNone(value) {
  if (value === undefined) return null;
  if (Array.isArray(value)) return value.map(nullForNone);
  if (typeof value === "object" && value !== null) {
    return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, nullForNone(item)]));
  }
  return value;
}

/** Checks a query in a Pyodide that has loaded `compilerBridge`. */
export function checkQueryIn(pyodide, query) {
  pyodide.globals.set("query_source", query);
  const proxy = pyodide.runPython("nql_check(query_source)");
  try {
    // Python's None (no error, no spans) arrives as undefined.
    const { error, spans } = proxy.toJs({ dict_converter: Object.fromEntries });
    return { error: error ?? null, spans: spans ?? null };
  } finally {
    proxy.destroy?.();
  }
}

/** The Python implementation as the shared interface: the playground's old `compilerBridge` on each catalog. */
export async function loadPyodideBridge() {
  const pyodide = await loadWithBridge(compilerBridge);
  // The queries and their catalogs, as the package `tests` they are in Python;
  // they import nothing but `nql` and each other.
  pyodide.FS.mkdirTree(`${corpusDir}/tests`);
  for (const file of ["__init__.py", "catalogs.py", "queries.py"]) {
    pyodide.FS.writeFile(`${corpusDir}/tests/${file}`, readFileSync(join(repoDir, "python/tests", file), "utf8"));
  }
  // The bridge's functions read its global `catalog`. Each family and
  // equivalence list of python/tests/queries.py (its `CORPUS`) holds its own.
  pyodide.runPython(`
sys.path.insert(0, "${corpusDir}")
from tests import queries
from tests.catalogs import CATALOGS

sample_catalog = catalog
corpus_catalogs = {entry.name: entry.catalog for entry in queries.CORPUS}

def catalog_named(name):
    if name == "sample":
        return sample_catalog
    if name in corpus_catalogs:
        return corpus_catalogs[name].build()
    return CATALOGS[name].build()
`);
  const use = (name) => {
    pyodide.globals.set("catalog_name", name);
    pyodide.runPython("catalog = catalog_named(catalog_name)");
  };
  return {
    name: "pyodide",
    pyodide,
    run: (catalog, query) => (use(catalog), runQueryIn(pyodide, query)),
    check: (catalog, query) => (use(catalog), checkQueryIn(pyodide, query)),
    schema: (catalog) => {
      use(catalog);
      const proxy = pyodide.runPython("describe_schema()");
      if (proxy === undefined) return null;
      try {
        return proxy.toJs({ dict_converter: Object.fromEntries });
      } finally {
        proxy.destroy();
      }
    },
  };
}

const compilerBridge = String.raw`
import json
import sys
import traceback

sys.path.insert(0, "/home/pyodide/staged-python")

from nql.error_format import format_snippet
from nql.errors import AnnotationError, ParseError
from nql.exec.executor import Executor
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter, format_lqp
from nql.planner.parser import Parser
from nql.values import to_json_value
from sample_catalog import make_catalog

parser = Parser()
catalog = make_catalog()


def describe_schema():
    # The schema panel is optional; a catalog it cannot describe must not
    # stop queries from running.
    try:
        from nql.tooling.schema_display import describe_schema as describe_catalog

        return describe_catalog(catalog)
    except Exception:
        return None


def describe_plan(lqp_node, builder, formatter):
    # The graph view is optional; without it the plan tab shows the text plan.
    try:
        from nql.tooling.plan_graph import lqp_graph

        return lqp_graph(lqp_node, source_span=builder.source_span, type_formatter=formatter)
    except Exception:
        return None


def describe_result_type(nql_type, formatter):
    # The Result tab draws its grid from this; without it, it shows JSON.
    try:
        from nql.tooling.schema_display import describe_type

        return describe_type("", nql_type, formatter)
    except Exception:
        return None


def span_to_json(span):
    if span is None:
        return None
    return {"start": span.start, "end": span.end}


def error_to_json(kind, error, query):
    return {
        "kind": kind,
        "message": str(error),
        "span": span_to_json(error.span),
        "snippet": format_snippet(error.span, query),
    }


def describe_spans(ast_node, builder):
    # Hover is optional like the schema and plan graph: None on any failure.
    # Spans count code points, as error spans do.
    try:
        from nql.tooling.schema_display import describe_type
        from nql.tooling.type_spans import typed_spans

        formatter = TypeFormatter()
        return [
            {
                "start": span.start,
                "end": span.end,
                "type_tree": describe_type("", nql_type, formatter),
            }
            for span, nql_type in typed_spans(ast_node, builder)
        ]
    except Exception:
        return None


def nql_check(query):
    # The check while typing: parse and build the LQP only, so nothing runs.
    # The query's error as run_nql reports it, or its hover types.
    # Any other failure is a bug: it is printed to the console, not shown.
    try:
        ast_node = parser.parse(query)
    except ParseError as error:
        return {"error": error_to_json("parse", error, query), "spans": None}
    except Exception:
        traceback.print_exc()
        return {"error": None, "spans": None}
    builder = Builder(catalog)
    try:
        builder.build(ast_node)
    except AnnotationError as error:
        return {"error": error_to_json("annotation", error, query), "spans": None}
    except Exception:
        traceback.print_exc()
        return {"error": None, "spans": None}
    return {"error": None, "spans": describe_spans(ast_node, builder)}


def run_nql(query):
    try:
        ast_node = parser.parse(query)
    except ParseError as error:
        return {"ok": False, "error": error_to_json("parse", error, query)}

    builder = Builder(catalog)
    try:
        lqp_node = builder.build(ast_node)
    except AnnotationError as error:
        return {"ok": False, "error": error_to_json("annotation", error, query)}
    result_type = lqp_node.output_type
    # One formatter per run names each alignment the same in every view. The
    # text plan formats first, so its names match format_lqp's on their own.
    formatter = TypeFormatter()
    plan = format_lqp(lqp_node, type_formatter=formatter)

    executor = Executor(catalog)
    try:
        result = executor.execute(lqp_node)
    except Exception as error:
        return {
            "ok": False,
            "error": {
                "kind": "execution",
                "message": str(error),
                "span": None,
                "snippet": None,
            },
        }

    return {
        "ok": True,
        "result": to_json_value(result),
        "plan": plan,
        "plan_graph": describe_plan(lqp_node, builder, formatter),
        "result_type": describe_result_type(result_type, formatter),
    }
`;
