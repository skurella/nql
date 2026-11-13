/**
 * Validates every runnable site example by running it through the NQL
 * interpreter via Pyodide (Node.js): the "supported" examples from
 * languageExamples.json, and the playground examples and `runs: true` snippets
 * from landingExamples.json.
 *
 * The JSON files are the single source of truth — both the pages and this test
 * read from them, so they cannot drift.
 *
 * Run: node scripts/check-examples.mjs
 * Exit code 1 if any query fails.
 */

import { readFileSync, readdirSync, statSync } from "fs";
import { join, dirname } from "path";
import { fileURLToPath } from "url";
import { loadPyodide } from "pyodide";

const __dirname = dirname(fileURLToPath(import.meta.url));
const webDir = join(__dirname, "..");

// ── Load examples ────────────────────────────────────────────────────────────

const examples = JSON.parse(readFileSync(join(webDir, "lib/languageExamples.json"), "utf8"));
const landing = JSON.parse(readFileSync(join(webDir, "lib/landingExamples.json"), "utf8"));
for (const [name, s] of Object.entries(landing.snippets)) {
  if (typeof s.runs !== "boolean" || typeof s.query !== "string") {
    console.error(`landingExamples.json: snippet "${name}" needs a boolean "runs" and a string "query"`);
    process.exit(1);
  }
}
const queries = [
  ...examples.supported.flatMap((section) => section.examples.map((ex) => ex.query)),
  ...landing.playground,
  ...Object.values(landing.snippets).filter((s) => s.runs).map((s) => s.query),
];

console.log(`Checking ${queries.length} runnable site examples ...\n`);

// ── Boot Pyodide ─────────────────────────────────────────────────────────────

const pyodide = await loadPyodide();

// ── Mount staged Python runtime (nql + lark, produced by stage-assets) ──────

const stagedPythonDir = join(webDir, ".generated/python");

function mountDir(pyPath, localPath) {
  pyodide.FS.mkdirTree(pyPath);
  for (const entry of readdirSync(localPath)) {
    const localFull = join(localPath, entry);
    const pyFull = `${pyPath}/${entry}`;
    if (statSync(localFull).isDirectory()) {
      mountDir(pyFull, localFull);
    } else {
      pyodide.FS.writeFile(pyFull, readFileSync(localFull, "utf8"));
    }
  }
}

mountDir("/home/pyodide/staged-python", stagedPythonDir);

// ── Bootstrap catalog and parser ─────────────────────────────────────────────
// Keep make_catalog() in sync with the compilerBridge in lib/nqlCompilerClient.ts.

await pyodide.runPythonAsync(`
import sys
sys.path.insert(0, "/home/pyodide/staged-python")

from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.parser import Parser
from nql.types import Alignment, FieldDef, FloatType, IntType, StructType, TextType

parser = Parser()


def make_catalog():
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


def run_query(query):
    ast = parser.parse(query)
    ann = Annotator(catalog)
    ann.annotate(ast)
    lqp = Builder(ann).build(ast)
    return Executor(catalog).execute(lqp)
`);

// ── Run each query ────────────────────────────────────────────────────────────

let passed = 0;
let failed = 0;

for (const query of queries) {
  try {
    pyodide.globals.set("_q", query);
    pyodide.runPython("run_query(_q)");
    console.log(`  ✓  ${query}`);
    passed++;
  } catch (err) {
    console.error(`  ✗  ${query}`);
    console.error(`     ${err.message?.split("\n")[0] ?? err}`);
    failed++;
  }
}

console.log(`\n${passed} passed, ${failed} failed`);
if (failed > 0) process.exit(1);
