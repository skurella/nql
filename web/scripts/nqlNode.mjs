/**
 * The NQL compiler in Node: the same wasm and glue the playground runs
 * (staged by stage-assets.mjs in public/nql/), over the sample catalog.
 * Used by scripts/tour-results.mjs and the tests in tests/.
 */

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { nqlGlueUrl, nqlWasmUrl, sampleCatalogJson } from "../lib/.generated/nqlWasm.ts";
import { WasmCompiler, glueImportUrl } from "../lib/nqlWasmRuntime.ts";

const webDir = join(dirname(fileURLToPath(import.meta.url)), "..");

let compiledWasm = null;

/** A `GlueLoader` that reads the staged files from disk. */
export const nodeLoader = {
  importGlue: () => import(glueImportUrl(pathToFileURL(join(webDir, "public", nqlGlueUrl)).href)),
  instantiate: (glue) => {
    compiledWasm ??= new WebAssembly.Module(readFileSync(join(webDir, "public", nqlWasmUrl)));
    glue.initSync({ module: compiledWasm });
  },
};

/** A compiler (`WasmCompiler`) over the catalog written as corpus.json writes one. */
export function loadCompiler(catalogJson) {
  return WasmCompiler.create(nodeLoader, catalogJson);
}

/**
 * Boots the compiler on the sample catalog, as the playground does, so what a
 * caller gets is what the playground computes. Each method throws on a failed
 * query.
 */
export async function loadNql() {
  const compiler = await loadCompiler(sampleCatalogJson);
  const queryError = ({ kind, message, snippet }) => {
    const text = `${kind} error: ${message}`;
    return new Error(snippet ? `${text}\n${snippet}` : text);
  };
  const run = (query) => {
    const response = compiler.runQuery(query);
    if (!response.ok) throw queryError(response.error);
    return response;
  };
  return {
    /** Runs a query, discarding the result. */
    run: (query) => void run(query),
    /**
     * A query's result and result type, as the Result tab gets them, and the
     * editor's hover types.
     */
    describe: (query) => {
      const { result, result_type } = run(query);
      // A fact the compiler left out after a trap in it is missing here, not null.
      if (result_type === undefined) throw new Error(`the result type of ${JSON.stringify(query)} is missing`);
      const { error, spans } = compiler.checkQuery(query);
      if (error !== null) throw queryError(error);
      if (spans === null) throw new Error(`the hover types of ${JSON.stringify(query)} are missing`);
      return { result, type: result_type, spans };
    },
    /** The sample catalog as the schema panel shows it. */
    schema: () => {
      // Null when describing the schema trapped.
      if (compiler.schema === null) throw new Error("the schema is missing");
      return compiler.schema;
    },
  };
}
