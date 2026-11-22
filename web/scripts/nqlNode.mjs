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

/**
 * Boots the interpreter on the playground's own bridge (`compilerBridge`), so
 * what a caller gets is what the playground computes. Each method throws on a
 * failed query and on a fact the playground would quietly go without.
 */
export async function loadNql() {
  const pyodide = await loadWithBridge(compilerBridge);
  const run = (query) => {
    const response = runQueryIn(pyodide, query);
    if (!response.ok) throw queryError(response.error);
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
      if (result_type === undefined) throw new Error("describe_result_type() failed");
      const { error, spans } = checkQueryIn(pyodide, query);
      if (error !== null) throw queryError(error);
      if (spans === null) throw new Error("describe_spans() failed");
      return { result, type: result_type, spans };
    },
    /** The sample catalog as the schema panel shows it. */
    schema: () => {
      const proxy = pyodide.runPython("describe_schema()");
      if (proxy === undefined) throw new Error("describe_schema() failed");
      try {
        return proxy.toJs({ dict_converter: Object.fromEntries });
      } finally {
        proxy.destroy();
      }
    },
  };
}

function queryError({ kind, message }) {
  return new Error(`${kind} error: ${message}`);
}
