/**
 * The Rust compiler (the wasm the playground runs, staged by
 * scripts/stage-assets.mjs) behind the interface of tests/support/pyodideBridge.mjs:
 * `{run(catalog, query), check(catalog, query), schema(catalog)}`, a catalog
 * named as there.
 */

import { nodeLoader } from "../../scripts/nqlNode.mjs";
import { catalogJson, catalogOf } from "./corpus.mjs";

export async function loadWasmBridge() {
  const glue = await nodeLoader.importGlue(0);
  nodeLoader.instantiate(glue);
  const sessions = new Map();
  const session = (name) => {
    if (!sessions.has(name)) sessions.set(name, new glue.Session(catalogJson[catalogOf(name)]));
    return sessions.get(name);
  };
  return {
    name: "wasm",
    glue,
    run: (catalog, query) => session(catalog).run(query),
    check: (catalog, query) => session(catalog).check(query),
    schema: (catalog) => session(catalog).schema(),
  };
}
