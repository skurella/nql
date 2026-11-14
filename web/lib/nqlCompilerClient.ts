import type { RunResponse, SchemaDisplayNode, TypedSpan } from "@/lib/types";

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
  /** The query's expression types, without running it; null if it does not type-check. */
  typesOf(query: string): TypedSpan[] | null;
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

export async function nqlTypes(query: string): Promise<TypedSpan[] | null> {
  const runtime = await ensureCompilerLoaded();
  return runtime.typesOf(query);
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
    typesOf(query: string) {
      pyodide.globals.set("query_source", query);
      // Python's None (no types) arrives as undefined.
      const proxy = pyodide.runPython("nql_types(query_source)") as PyodideProxy | undefined;
      if (proxy === undefined) return null;
      try {
        return proxy.toJs({ dict_converter: Object.fromEntries }) as TypedSpan[];
      } finally {
        proxy.destroy?.();
      }
    },
  };
}

/**
 * Runs a query in a Pyodide that has loaded `compilerBridge`. An int beyond
 * An int with |n| >= 2^53 - 1
 * arrives as a `bigint`.
 */
export function runQueryIn(pyodide: Pick<PyodideApi, "globals" | "runPython">, query: string): RunResponse {
  pyodide.globals.set("query_source", query);
  const proxy = pyodide.runPython("run_nql(query_source)") as PyodideProxy;
  try {
    return proxy.toJs({ dict_converter: Object.fromEntries }) as RunResponse;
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

sys.path.insert(0, "/home/pyodide/staged-python")

from nql.error_format import format_snippet
from nql.errors import AnnotationError, ParseError
from nql.exec.executor import Executor
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.lqp_format import TypeFormatter, format_lqp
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

        return describe_type("", nql_type, (), formatter)
    except Exception:
        return None


def span_to_json(span):
    if span is None:
        return None
    return {"start": span.start, "end": span.end}


def nql_types(query):
    # The editor's hover types, while typing: parse and annotate only, so
    # nothing runs or is logged. Spans count code points, as error spans do.
    # Optional like the schema and plan graph: None on any failure.
    try:
        from nql.tooling.schema_display import describe_type
        from nql.tooling.type_spans import typed_spans

        ast_node = parser.parse(query)
        annotator = Annotator(catalog)
        annotator.annotate(ast_node)
        formatter = TypeFormatter()
        return [
            {
                "start": span.start,
                "end": span.end,
                "type_tree": describe_type("", nql_type, (), formatter),
            }
            for span, nql_type in typed_spans(ast_node, annotator)
        ]
    except Exception:
        return None


def run_nql(query):
    try:
        ast_node = parser.parse(query)
    except ParseError as error:
        return {
            "ok": False,
            "run_id": 0,
            "error": {
                "kind": "parse",
                "message": str(error),
                "span": span_to_json(error.span),
                "snippet": format_snippet(error.span, query),
            },
        }

    annotator = Annotator(catalog)
    try:
        result_type = annotator.annotate(ast_node)
    except AnnotationError as error:
        return {
            "ok": False,
            "run_id": 0,
            "error": {
                "kind": "annotation",
                "message": str(error),
                "span": span_to_json(error.span),
                "snippet": format_snippet(error.span, query),
            },
        }

    builder = Builder(annotator)
    lqp_node = builder.build(ast_node)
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
            "run_id": 0,
            "error": {
                "kind": "execution",
                "message": str(error),
                "span": None,
                "snippet": None,
            },
        }

    return {
        "ok": True,
        "run_id": 0,
        "result": json.loads(json.dumps(result)),
        "plan": plan,
        "plan_graph": describe_plan(lqp_node, builder, formatter),
        "result_type": describe_result_type(result_type, formatter),
    }
`;
