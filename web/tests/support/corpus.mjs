/**
 * The query corpus of python/tests/queries.py, as rust/corpus/corpus.json
 * writes it: each family (with the catalog it runs on) and each list of
 * equivalent queries, in the order the Python module defines them.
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

/** The name of the catalog (of `corpus.catalogs`) a family or equivalence list runs on. */
export function catalogOf(name) {
  if (name in corpus.catalogs) return name;
  const family = corpus.families.find((candidate) => candidate.name === name);
  if (family) return family.catalog;
  if (name in corpus.equivalence_catalogs) return corpus.equivalence_catalogs[name];
  throw new Error(`no catalog for ${name}`);
}

/**
 * Every family and equivalence list as `[name, queries]`; an equivalence
 * list's pairs contribute each query once.
 */
export const corpusEntries = corpus.order.map((name) => {
  const family = corpus.families.find((candidate) => candidate.name === name);
  if (family) return [name, family.queries];
  const found = [];
  for (const pair of corpus.equivalences[name]) {
    found.push(...pair.filter((query) => !found.includes(query)));
  }
  return [name, found];
});
