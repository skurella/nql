/**
 * The NQL interpreter in Node, through Pyodide, over the sample catalog: the
 * same staged Python runtime (from stage-assets) and bridge the playground runs.
 * Used by scripts/tour-results.mjs and the tests in tests/.
 */

import { readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { loadPyodide } from "pyodide";

import { checkQueryIn, compilerBridge, runQueryIn } from "../lib/nqlCompilerClient.ts";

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

/** A Pyodide with the staged runtime mounted and `bridge` (Python source) run. */
export async function loadWithBridge(bridge) {
  const pyodide = await loadPyodide();
  mountDir(pyodide, "/home/pyodide/staged-python", stagedPythonDir);
  await pyodide.runPythonAsync(bridge);
  return pyodide;
}

// The bridge turns a failed step into None or an error message, as the
// playground wants. This reruns the step without its `try`, so the cause
// surfaces with its traceback.
const RERUN_UNCAUGHT = `
def rerun_uncaught(query, step):
    from nql.tooling.schema_display import describe_schema as describe_catalog, describe_type
    from nql.tooling.type_spans import typed_spans

    if step == "schema":
        describe_catalog(catalog)
        return
    ast_node = parser.parse(query)
    builder = Builder(catalog)
    lqp_node = builder.build(ast_node)
    if step == "execution":
        Executor(catalog).execute(lqp_node)
    elif step == "result type":
        # The formatter has named the plan's alignments first, as in run_nql.
        from nql.tooling.plan_graph import lqp_graph

        formatter = TypeFormatter()
        format_lqp(lqp_node, type_formatter=formatter)
        try:
            lqp_graph(lqp_node, source_span=builder.source_span, type_formatter=formatter)
        except Exception:
            pass
        describe_type("", lqp_node.output_type, formatter)
    elif step == "hover types":
        formatter = TypeFormatter()
        for _, nql_type in typed_spans(ast_node, builder):
            describe_type("", nql_type, formatter)
`;

/**
 * Boots the interpreter on the playground's own bridge (`compilerBridge`), so
 * what a caller gets is what the playground computes. Each method throws on a
 * failed query and on a fact the playground would quietly go without.
 */
export async function loadNql() {
  const pyodide = await loadWithBridge(compilerBridge);
  pyodide.runPython(RERUN_UNCAUGHT);
  /** An error for a failed step, caused by the Python exception that step raises. */
  const failure = (message, query, step) => {
    pyodide.globals.set("_q", query);
    try {
      pyodide.runPython(`rerun_uncaught(_q, ${JSON.stringify(step)})`);
    } catch (cause) {
      return new Error(message, { cause });
    }
    return new Error(`${message} (the step succeeds outside the bridge)`);
  };
  const queryError = (query, { kind, message, snippet }) => {
    const text = `${kind} error: ${message}`;
    if (kind === "execution") return failure(text, query, "execution");
    return new Error(snippet ? `${text}\n${snippet}` : text);
  };
  const run = (query) => {
    const response = runQueryIn(pyodide, query);
    if (!response.ok) throw queryError(query, response.error);
    return response;
  };
  return {
    /** Runs a query, discarding the result. */
    run: (query) => void run(query),
    /**
     * A query's result and result type, as the Result tab gets them, and the
     * editor's hover types.
     */
    describe: (query) => {
      const { result, result_type } = run(query);
      if (result_type === undefined) throw failure("describe_result_type() failed", query, "result type");
      const { error, spans } = checkQueryIn(pyodide, query);
      if (error !== null) throw queryError(query, error);
      if (spans === null) throw failure("describe_spans() failed", query, "hover types");
      return { result, type: result_type, spans };
    },
    /** The sample catalog as the schema panel shows it. */
    schema: () => {
      const proxy = pyodide.runPython("describe_schema()");
      if (proxy === undefined) throw failure("describe_schema() failed", "", "schema");
      try {
        return proxy.toJs({ dict_converter: Object.fromEntries });
      } finally {
        proxy.destroy();
      }
    },
  };
}
