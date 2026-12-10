/**
 * The Rust compiler (the wasm the playground runs, staged by
 * scripts/stage-assets.mjs) behind the interface of tests/support/pyodideBridge.mjs:
 * `{run(catalog, query), check(catalog, query), schema(catalog)}`, a catalog
 * named as there.
 */

import { nodeLoader } from "../../scripts/nqlNode.mjs";
import { catalogJson, catalogOf } from "./corpus.mjs";

export async function loadWasmBridge() {
  const glue = await nodeLoader.importGlue();
  nodeLoader.instantiate(glue);
  const sessions = new Map();
  const session = (name) => {
    if (!sessions.has(name)) sessions.set(name, new glue.Session(catalogJson[catalogOf(name)]));
    return sessions.get(name);
  };
  return {
    name: "wasm",
    glue,
    // The two calls each, as WasmCompiler makes them, without its trap handling.
    run: (catalog, query) => {
      const run = session(catalog).run(query);
      return run.ok ? { ...run, ...session(catalog).run_facts(query) } : run;
    },
    check: (catalog, query) => {
      const check = session(catalog).check(query);
      return check.error === null ? { error: null, spans: session(catalog).check_spans(query) } : check;
    },
    schema: (catalog) => session(catalog).schema(),
  };
}
