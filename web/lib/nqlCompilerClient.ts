import type { RunResponse } from "@/lib/types";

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
from nql.errors import AnnotationError, ParseError
from nql.exec.executor import Executor
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.lqp_format import format_lqp
from nql.planner.parser import Parser
from nql.types import Alignment, FieldDef, FloatType, IntType, StructType, TextType

parser = Parser()


def make_catalog():
    catalog = SchemaCatalog()
    book_alignment = Alignment()
    book_type = StructType(
        fields=(
            FieldDef("title", TextType()),
            FieldDef("author", TextType()),
            FieldDef("year", IntType()),
            FieldDef("price", FloatType()),
            FieldDef("pages", IntType()),
            FieldDef("rating", FloatType()),
        ),
        cardinality=(book_alignment,),
    )
    catalog.register(
        "books",
        book_type,
        [
            {
                "title": "The Pragmatic Programmer",
                "author": "Hunt & Thomas",
                "year": 1999,
                "price": 39.99,
                "pages": 352,
                "rating": 4.8,
            },
            {
                "title": "Clean Code",
                "author": "Robert C. Martin",
                "year": 2008,
                "price": 35.99,
                "pages": 431,
                "rating": 4.5,
            },
            {
                "title": "Designing Data-Intensive Applications",
                "author": "Martin Kleppmann",
                "year": 2017,
                "price": 45.99,
                "pages": 592,
                "rating": 4.9,
            },
            {
                "title": "The Art of Computer Programming",
                "author": "Donald Knuth",
                "year": 1968,
                "price": 89.99,
                "pages": 3168,
                "rating": 4.7,
            },
            {
                "title": "SICP",
                "author": "Abelson & Sussman",
                "year": 1996,
                "price": 29.99,
                "pages": 657,
                "rating": 4.6,
            },
        ],
    )
    catalog.register(
        "store",
        StructType(
            fields=(
                FieldDef("name", TextType()),
                FieldDef("city", TextType()),
                FieldDef("discount_rate", FloatType()),
                FieldDef("membership_fee", FloatType()),
            )
        ),
        {
            "name": "Bits & Books",
            "city": "Berlin",
            "discount_rate": 0.1,
            "membership_fee": 20.0,
        },
    )
    return catalog


catalog = make_catalog()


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
            },
        }

    return {
        "ok": True,
        "run_id": 0,
        "result": json.loads(json.dumps(result)),
        "plan": plan,
    }
`;
