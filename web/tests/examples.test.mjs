/**
 * Validates every runnable site example by running it through the NQL
 * interpreter via Pyodide (Node.js): the "supported" examples from
 * languageExamples.json, and the playground examples and `runs: true` snippets
 * from landingExamples.json.
 *
 * The JSON files are the single source of truth — both the pages and this test
 * read from them, so they cannot drift.
 *
 * Run with `npm test`.
 */

import assert from "node:assert/strict";
import { readFileSync, readdirSync, statSync } from "fs";
import { before, test } from "node:test";
import { join, dirname } from "path";
import { fileURLToPath } from "url";
import { loadPyodide } from "pyodide";

const __dirname = dirname(fileURLToPath(import.meta.url));
const webDir = join(__dirname, "..");

// ── Load examples ────────────────────────────────────────────────────────────

const examples = JSON.parse(readFileSync(join(webDir, "lib/languageExamples.json"), "utf8"));
const landing = JSON.parse(readFileSync(join(webDir, "lib/landingExamples.json"), "utf8"));

test("landingExamples.json snippets have a boolean `runs` and a string `query`", () => {
  for (const [name, s] of Object.entries(landing.snippets)) {
    assert.equal(typeof s.runs, "boolean", `snippet "${name}": runs`);
    assert.equal(typeof s.query, "string", `snippet "${name}": query`);
  }
});

const queries = [
  ...examples.supported.flatMap((section) => section.examples.map((ex) => ex.query)),
  ...landing.playground,
  ...Object.values(landing.snippets).filter((s) => s.runs).map((s) => s.query),
];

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

// ── Boot Pyodide, bootstrap catalog and parser ───────────────────────────────

let pyodide;

before(async () => {
  pyodide = await loadPyodide();
  mountDir("/home/pyodide/staged-python", stagedPythonDir);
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
});

// ── Run each query ────────────────────────────────────────────────────────────

for (const query of queries) {
  test(JSON.stringify(query), () => {
    pyodide.globals.set("_q", query);
    pyodide.runPython("run_query(_q)");
  });
}
