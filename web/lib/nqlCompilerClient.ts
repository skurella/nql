import type { RunResponse, SchemaDisplayNode } from "@/lib/types";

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
    runQuery(query: string) {
      pyodide.globals.set("query_source", query);
      const proxy = pyodide.runPython("run_nql(query_source)") as PyodideProxy;
      try {
        return proxy.toJs({ dict_converter: Object.fromEntries }) as RunResponse;
      } finally {
        proxy.destroy?.();
      }
    },
  };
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

const compilerBridge = String.raw`
import json
import sys

sys.path.insert(0, "/home/pyodide/staged-python")

from nql.catalog import SchemaCatalog
from nql.error_format import format_snippet
from nql.errors import AnnotationError, ParseError
from nql.exec.executor import Executor
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.lqp_format import format_lqp
from nql.planner.parser import Parser
from nql.types import Alignment, FieldDef, FloatType, IntType, StructType, TextType

parser = Parser()


def make_catalog():
    # Keep in sync with scripts/check-examples.mjs.
    catalog = SchemaCatalog()

    # ── customers (with nested orders → items + shipments) ──────────
    items_align = Alignment()
    item_type = StructType(
        fields=(
            FieldDef("name", TextType()),
            FieldDef("quantity", IntType()),
            FieldDef("price", FloatType()),
        ),
        cardinality=(items_align,),
    )
    shipments_align = Alignment()
    shipment_type = StructType(
        fields=(
            FieldDef("carrier", TextType()),
            FieldDef("cost", FloatType()),
        ),
        cardinality=(shipments_align,),
    )
    orders_align = Alignment()
    order_type = StructType(
        fields=(
            FieldDef("created", TextType()),
            FieldDef("status", TextType()),
            FieldDef("items", item_type),
            FieldDef("shipments", shipment_type),
        ),
        cardinality=(orders_align,),
    )
    customers_align = Alignment()
    catalog.register(
        "customers",
        StructType(
            fields=(
                FieldDef("id", IntType()),
                FieldDef("name", TextType()),
                FieldDef("email", TextType()),
                FieldDef("country", TextType()),
                FieldDef("orders", order_type),
            ),
            cardinality=(customers_align,),
        ),
        [
            {
                "id": 1, "name": "Alice", "email": "alice@example.com", "country": "NL",
                "orders": [
                    {
                        "created": "2024-01-15", "status": "shipped",
                        "items": [
                            {"name": "Headphones", "quantity": 1, "price": 79.00},
                            {"name": "Cable",      "quantity": 2, "price":  9.50},
                        ],
                        "shipments": [{"carrier": "DHL", "cost": 5.00}],
                    },
                    {
                        "created": "2024-02-20", "status": "pending",
                        "items": [
                            {"name": "Keyboard", "quantity": 1, "price": 129.00},
                        ],
                        "shipments": [{"carrier": "DHL", "cost": 5.00}],
                    },
                ],
            },
            {
                "id": 2, "name": "Bob", "email": "bob@example.com", "country": "DE",
                "orders": [
                    {
                        "created": "2024-01-28", "status": "shipped",
                        "items": [
                            {"name": "Monitor", "quantity": 1, "price": 349.00},
                            {"name": "Stand",   "quantity": 1, "price":  49.00},
                        ],
                        "shipments": [{"carrier": "FedEx", "cost": 12.00}],
                    },
                ],
            },
            {
                "id": 3, "name": "Carol", "email": "carol@example.com", "country": "NL",
                "orders": [
                    {
                        "created": "2024-03-05", "status": "delivered",
                        "items": [
                            {"name": "Headphones", "quantity": 2, "price": 79.00},
                        ],
                        "shipments": [
                            {"carrier": "DHL", "cost": 5.00},
                            {"carrier": "DHL", "cost": 3.00},
                        ],
                    },
                ],
            },
        ],
    )

    return catalog


catalog = make_catalog()


def describe_schema():
    # The schema panel is optional; a catalog it cannot describe must not
    # stop queries from running.
    try:
        return catalog.describe()
    except Exception:
        return None


def span_to_json(span):
    if span is None:
        return None
    return {"start": span.start, "end": span.end}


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
        annotator.annotate(ast_node)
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
    plan = format_lqp(lqp_node)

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
    }
`;
