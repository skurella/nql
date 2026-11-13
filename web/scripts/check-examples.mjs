/**
 * Validates every "supported" example from languageExamples.json by running it
 * through the NQL interpreter via Pyodide (Node.js).
 *
 * The examples in languageExamples.json are the single source of truth — both
 * the language page and this test read from the same file, so they cannot drift.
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
const queries = examples.supported.flatMap((section) => section.examples.map((ex) => ex.query));

console.log(`Checking ${queries.length} examples from languageExamples.json ...\n`);

// ── Boot Pyodide ─────────────────────────────────────────────────────────────

const pyodide = await loadPyodide();

// ── Mount staged Python runtime (nql, lark, sample_catalog; from stage-assets)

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

await pyodide.runPythonAsync(`
import sys
sys.path.insert(0, "/home/pyodide/staged-python")

from nql.exec.executor import Executor
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.parser import Parser
from sample_catalog import make_catalog

parser = Parser()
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
