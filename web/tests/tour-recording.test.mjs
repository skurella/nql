/**
 * NQL ints are arbitrary-precision. Checks that the tour's recorded results
 * (scripts/tourRecording.mjs) read back with every int exact: one with
 * |n| >= 2^53 - 1 as the same `bigint` the playground gets.
 *
 * Run with `npm test` (Node 22.18+, for .ts imports).
 */

import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { pathToFileURL } from "node:url";

import { resultLiteral } from "../lib/resultJson.ts";
import { loadNql } from "../scripts/nqlNode.mjs";
import { tourResultsModule } from "../scripts/tourRecording.mjs";

let nql;
const dir = mkdtempSync(join(tmpdir(), "tour-recording-"));
before(async () => {
  nql = await loadNql();
});
after(() => rmSync(dir, { recursive: true, force: true }));

/** The recorded results of `queries`, read back as the tour reads them. */
async function recorded(queries) {
  const path = join(dir, `tourResults-${queries.length}-${Date.now()}.ts`);
  writeFileSync(path, tourResultsModule(nql, queries));
  return (await import(pathToFileURL(path).href)).default;
}

test("a recorded int beyond 2^53 reads back exact", async () => {
  const query = "{big: 9007199254740993, neg: -9007199254740993, small: 9007199254740990}";
  const { examples } = await recorded([query]);
  assert.deepEqual(examples[query].result, { big: 9007199254740993n, neg: -9007199254740993n, small: 9007199254740990 });
});

test("resultLiteral writes bigints as literals and None as null", () => {
  assert.equal(resultLiteral({ a: 9007199254740993n, b: [undefined, 1.5, "x"] }), '{"a":9007199254740993n,"b":[null,1.5,"x"]}');
});
