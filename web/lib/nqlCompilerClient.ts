import type { QueryCheck, RunResponse, SchemaDisplayNode } from "@/lib/types";

interface PyodideApi {
  FS: {
    mkdirTree(path: string): void;
    writeFile(path: string, contents: string): void;
  };
  globals: {
    set(name: string, value: unknown): void;
  };
  loadPackage(name: string): Promise<void>;
  runPython(code: string): unknown;
  runPythonAsync(code: string): Promise<unknown>;
}

interface PyodideProxy {
  toJs(options?: { dict_converter?: (entries: Iterable<[string, unknown]>) => unknown }): unknown;
  destroy?: () => void;
}

interface CompilerRuntime {
  runQuery(query: string): RunResponse;
  /** Parses the query and builds its LQP without running it. */
  checkQuery(query: string): QueryCheck;
  /** The sample catalog's schema; null if it could not be described. */
  schema: SchemaDisplayNode[] | null;
}

interface PythonManifestResponse {
  ok: boolean;
  files?: Array<{ path: string; content: string }>;
  error?: string;
}

const PYODIDE_INDEX_URL = "/pyodide/";
const STAGED_PYTHON_ROOT = "/home/pyodide/staged-python";

let runtimePromise: Promise<CompilerRuntime> | null = null;

export class PythonRuntimeUnauthorizedError extends Error {
  constructor() {
    super("unauthorized");
    this.name = "PythonRuntimeUnauthorizedError";
  }
}

export function ensureCompilerLoaded(): Promise<CompilerRuntime> {
  if (!runtimePromise) {
    runtimePromise = initializeRuntime().catch((error) => {
      runtimePromise = null;
      throw error;
    });
  }
  return runtimePromise;
}

export async function runNqlQuery(query: string): Promise<RunResponse> {
  const runtime = await ensureCompilerLoaded();
  return runtime.runQuery(query);
}

export async function checkNqlQuery(query: string): Promise<QueryCheck> {
  const runtime = await ensureCompilerLoaded();
  return runtime.checkQuery(query);
}

async function initializeRuntime(): Promise<CompilerRuntime> {
  const manifest = await fetchPythonManifest();
  await loadPyodideScript();
  const pyodide = await (
    globalThis as unknown as {
      loadPyodide: (options: { indexURL: string }) => Promise<PyodideApi>;
    }
  ).loadPyodide({ indexURL: PYODIDE_INDEX_URL });

  mountPythonFiles(pyodide, manifest, STAGED_PYTHON_ROOT);
  await pyodide.runPythonAsync(compilerBridge);

  return {
    schema: readSchema(pyodide),
    runQuery: (query: string) => runQueryIn(pyodide, query),
    checkQuery: (query: string) => checkQueryIn(pyodide, query),
  };
}

/**
 * Runs a query in a Pyodide that has loaded `compilerBridge`. An int with
 * |n| >= 2^53 arrives as a `bigint`, and a null in the result as `null`.
 */
export function runQueryIn(pyodide: Pick<PyodideApi, "globals" | "runPython">, query: string): RunResponse {
  pyodide.globals.set("query_source", query);
  const proxy = pyodide.runPython("run_nql(query_source)") as PyodideProxy;
  try {
    const response = proxy.toJs({ dict_converter: Object.fromEntries }) as RunResponse;
    return response.ok ? { ...response, result: nullForNone(response.result) } : response;
  } finally {
    proxy.destroy?.();
  }
}

/** A converted Python value with each None, which Pyodide hands over as `undefined`, as `null`. */
export function nullForNone(value: unknown): unknown {
  if (value === undefined) return null;
  if (Array.isArray(value)) return value.map(nullForNone);
  if (typeof value === "object" && value !== null) {
    return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, nullForNone(item)]));
  }
  return value;
}

/** Checks a query in a Pyodide that has loaded `compilerBridge`. */
export function checkQueryIn(pyodide: Pick<PyodideApi, "globals" | "runPython">, query: string): QueryCheck {
  pyodide.globals.set("query_source", query);
  const proxy = pyodide.runPython("nql_check(query_source)") as PyodideProxy;
  try {
    // Python's None (no error, no spans) arrives as undefined.
    const { error, spans } = proxy.toJs({ dict_converter: Object.fromEntries }) as Partial<QueryCheck>;
    return { error: error ?? null, spans: spans ?? null };
  } finally {
    proxy.destroy?.();
  }
}

function readSchema(pyodide: PyodideApi): SchemaDisplayNode[] | null {
  const proxy = pyodide.runPython("describe_schema()") as PyodideProxy | undefined;
  // Python None arrives as undefined, not as a proxy.
  if (proxy === undefined) return null;
  try {
    return proxy.toJs({ dict_converter: Object.fromEntries }) as SchemaDisplayNode[];
  } finally {
    proxy.destroy?.();
  }
}

async function fetchPythonManifest(): Promise<PythonManifestResponse["files"]> {
  const response = await fetch("/api/python", { credentials: "same-origin" });
  if (response.status === 401) {
    throw new PythonRuntimeUnauthorizedError();
  }
  if (!response.ok) {
    throw new Error(`Failed to load NQL python runtime: HTTP ${response.status}`);
  }
  const data = (await response.json()) as PythonManifestResponse;
  if (!data.ok || !data.files) {
    throw new Error(data.error ?? "Failed to load NQL python runtime");
  }
  return data.files;
}

async function loadPyodideScript(): Promise<void> {
  if (typeof (globalThis as { loadPyodide?: unknown }).loadPyodide === "function") {
    return;
  }
  const scriptUrl = `${PYODIDE_INDEX_URL}pyodide.js`;
  await new Promise<void>((resolve, reject) => {
    const script = document.createElement("script");
    script.src = scriptUrl;
    script.async = true;
    script.onload = () => resolve();
    script.onerror = () => reject(new Error(`Failed to load ${scriptUrl}`));
    document.head.appendChild(script);
  });
}

function mountPythonFiles(
  pyodide: PyodideApi,
  files: Array<{ path: string; content: string }> | undefined,
  destinationRoot: string,
): void {
  pyodide.FS.mkdirTree(destinationRoot);
  if (!files) return;
  const seenDirectories = new Set<string>();
  for (const file of files) {
    const segments = file.path.split("/");
    const fileName = segments.pop() ?? file.path;
    let currentDirectory = destinationRoot;
    for (const segment of segments) {
      currentDirectory = `${currentDirectory}/${segment}`;
      if (!seenDirectories.has(currentDirectory)) {
        pyodide.FS.mkdirTree(currentDirectory);
        seenDirectories.add(currentDirectory);
      }
    }
    pyodide.FS.writeFile(`${currentDirectory}/${fileName}`, file.content);
  }
}

export const compilerBridge = String.raw`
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
    # The check while typing: parse and build the LQP only, so nothing runs
    # or is logged. The query's error as run_nql reports it, or its hover types.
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
        "result": json.loads(json.dumps(result)),
        "plan": plan,
        "plan_graph": describe_plan(lqp_node, builder, formatter),
        "result_type": describe_result_type(result_type, formatter),
    }
`;
