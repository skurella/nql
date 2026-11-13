/**
 * Validates every runnable site example by running it through the NQL
 * interpreter via Pyodide (Node.js): the "supported" examples from
 * languageExamples.json, and the playground examples and `runs: true` snippets
 * from landingExamples.json.
 *
 * The tour examples in tourExamples.json also store their result, which the
 * language page shows; this test fails when a stored result is stale. Rewrite
 * the stored results with `UPDATE_EXAMPLE_RESULTS=1 npm test`.
 *
 * The JSON files are the single source of truth — both the pages and this test
 * read from them, so they cannot drift.
 *
 * Run with `npm test`.
 */

import assert from "node:assert/strict";
import { readFileSync, readdirSync, statSync, writeFileSync } from "fs";
import { after, before, test } from "node:test";
import { join, dirname } from "path";
import { fileURLToPath } from "url";
import { loadPyodide } from "pyodide";

const __dirname = dirname(fileURLToPath(import.meta.url));
const webDir = join(__dirname, "..");

// ── Load examples ────────────────────────────────────────────────────────────

const examples = JSON.parse(readFileSync(join(webDir, "lib/languageExamples.json"), "utf8"));
const landing = JSON.parse(readFileSync(join(webDir, "lib/landingExamples.json"), "utf8"));
const tourPath = join(webDir, "lib/tourExamples.json");
const tour = JSON.parse(readFileSync(tourPath, "utf8"));
const updateResults = process.env.UPDATE_EXAMPLE_RESULTS === "1";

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
import json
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


def run_query_json(query):
    # The result and its type, as the playground's Result tab gets them.
    from nql.planner.lqp_format import TypeFormatter
    from nql.tooling.schema_display import describe_type

    ast = parser.parse(query)
    ann = Annotator(catalog)
    result_type = ann.annotate(ast)
    result = Executor(catalog).execute(Builder(ann).build(ast))
    return json.dumps({"result": result, "type": describe_type("", result_type, (), TypeFormatter())})
`);
});

// ── Run each query ────────────────────────────────────────────────────────────

for (const query of queries) {
  test(JSON.stringify(query), () => {
    pyodide.globals.set("_q", query);
    pyodide.runPython("run_query(_q)");
  });
}

test("tour schema", () => {
  const schema = JSON.parse(
    pyodide.runPython("from nql.tooling.schema_display import describe_schema\njson.dumps(describe_schema(catalog))"),
  );
  if (updateResults) {
    tour.schema = schema;
  } else {
    assert.deepEqual(schema, tour.schema, "stored schema is stale; run UPDATE_EXAMPLE_RESULTS=1 npm test");
  }
});

for (const step of tour.steps) {
  for (const example of step.examples) {
    test(`tour ${step.id}: ${JSON.stringify(example.query)}`, () => {
      pyodide.globals.set("_q", example.query);
      const { result, type } = JSON.parse(pyodide.runPython("run_query_json(_q)"));
      if (updateResults) {
        example.result = result;
        example.type = type;
      } else {
        const stale = "stored result is stale; run UPDATE_EXAMPLE_RESULTS=1 npm test";
        assert.deepEqual(result, example.result, stale);
        assert.deepEqual(type, example.type, stale);
      }
    });
  }
}

after(() => {
  if (updateResults) writeFileSync(tourPath, JSON.stringify(tour, null, 2) + "\n");
});
