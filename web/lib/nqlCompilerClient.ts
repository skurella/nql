import { nqlGlueUrl, nqlWasmUrl, sampleCatalogJson } from "@/lib/.generated/nqlWasm";
import { WasmCompiler, type CompilerRuntime, type GlueLoader, type NqlGlue } from "@/lib/nqlWasmRuntime";
import type { QueryCheck, RunResponse } from "@/lib/types";

let runtimePromise: Promise<CompilerRuntime> | null = null;
let compiledWasm: Promise<WebAssembly.Module> | null = null;

/**
 * The wasm, compiled once while it downloads. A rebuild after a trap
 * instantiates this module again instead of fetching it.
 */
function compileWasm(): Promise<WebAssembly.Module> {
  compiledWasm ??= WebAssembly.compileStreaming(fetch(nqlWasmUrl)).catch(async () => {
    // A server that does not send `application/wasm` fails the streaming compile.
    const response = await fetch(nqlWasmUrl);
    if (!response.ok) throw new Error(`Failed to load the NQL compiler: HTTP ${response.status}`);
    return WebAssembly.compile(await response.arrayBuffer());
  });
  compiledWasm.catch(() => {
    compiledWasm = null;
  });
  return compiledWasm;
}

const loader: GlueLoader = {
  importGlue: (generation) => {
    // A fresh URL makes the browser evaluate the glue anew: a new instance.
    const url = generation === 0 ? nqlGlueUrl : `${nqlGlueUrl}?rebuild=${generation}`;
    return import(/* webpackIgnore: true */ /* turbopackIgnore: true */ url) as Promise<NqlGlue>;
  },
  instantiate: async (glue) => {
    await glue.default({ module_or_path: await compileWasm() });
  },
};

export function ensureCompilerLoaded(): Promise<CompilerRuntime> {
  if (!runtimePromise) {
    void compileWasm().catch(() => {});
    runtimePromise = WasmCompiler.create(loader, sampleCatalogJson).catch((error) => {
      runtimePromise = null;
      throw error;
    });
  }
  return runtimePromise;
}

/** Runs a query. Throws if the compiler trapped, which the playground shows as an execution error. */
export async function runNqlQuery(query: string): Promise<RunResponse> {
  const runtime = await ensureCompilerLoaded();
  await runtime.ready();
  return runtime.runQuery(query);
}

export async function checkNqlQuery(query: string): Promise<QueryCheck> {
  const runtime = await ensureCompilerLoaded();
  await runtime.ready();
  return runtime.checkQuery(query);
}
