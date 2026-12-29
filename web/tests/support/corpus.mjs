/**
 * The query corpus of python/tests/queries.py (its `CORPUS`), as
 * rust/corpus/corpus.json writes it: each family and each list of equivalent
 * queries, in the order the Python module defines them, with the name of the
 * catalog it runs on.
 */

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { catalogTexts } from "../../scripts/corpusCatalogs.mjs";

const repoDir = join(dirname(fileURLToPath(import.meta.url)), "../../..");

const corpusText = readFileSync(join(repoDir, "rust/corpus/corpus.json"), "utf8");
export const corpus = JSON.parse(corpusText);

/** The text of each catalog, as the Rust compiler reads it (see scripts/corpusCatalogs.mjs). */
export const catalogJson = catalogTexts(corpusText);

/**
 * Every family and equivalence list as `{name, catalog, queries}`; an
 * equivalence list's pairs contribute each query once.
 */
export const corpusEntries = corpus.corpus.map(({ name, catalog, queries, pairs }) => ({
  name,
  catalog,
  queries: queries ?? [...new Set(pairs.flat())],
}));
