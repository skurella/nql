/**
 * The NQL compiler (rust/crates/nql-wasm) behind the playground's
 * `CompilerRuntime`, independent of how its files are loaded: the browser
 * client (nqlCompilerClient.ts) and Node (scripts/nqlNode.mjs) each give a
 * `GlueLoader`.
 *
 * A Rust panic is a wasm trap and leaves the instance unusable, and a deep
 * query can exhaust the engine's own stack (a `RangeError`). Either way the
 * compiler rebuilds itself before the next call: it imports the glue module
 * again under a fresh URL, which instantiates the wasm anew, and makes a new
 * session over the same catalog. The glue module cache is per page or process,
 * not per compiler, so every import after the first takes a fresh URL
 * (`glueImportUrl`): no two imports share an instance.
 *
 * What a query needs is one call into the wasm and each optional fact another,
 * so a trap in a fact (plan graph, result type, hovers, schema) costs that
 * fact only: it is left out, as the Python bridge left out a failed one.
 *
 * No runtime `@/` imports: Node loads this file directly.
 */

import type { PlanGraph, QueryCheck, RunResponse, SchemaDisplayNode, TypedSpan } from "@/lib/types";

/** What the glue (`wasm-bindgen --target web`) exports that the playground uses. */
export interface NqlGlue {
  Session: new (catalogJson: string) => NqlSession;
  /** Traps; the test that a trap is recovered from. */
  panic_for_test(): void;
  /** Python's `repr` literals in a plan as NQL literals (the playground snapshot test). */
  rust_literals_of_python_plan(plan: string): string;
  /** Instantiates asynchronously (browser). */
  default(init: { module_or_path: WebAssembly.Module }): Promise<unknown>;
  /** Instantiates synchronously (Node). */
  initSync(init: { module: WebAssembly.Module }): unknown;
}

/** A catalog's compiler; its methods return what the Python bridge's functions did. */
export interface NqlSession {
  /** The run without its optional facts: `{ok, result, plan}` or `{ok: false, error}`. */
  run(query: string): RunResponse;
  /** The optional facts of a run; null if the query does not build. */
  run_facts(query: string): { plan_graph: PlanGraph; result_type: SchemaDisplayNode } | null;
  /** The check's error, with `spans` null. */
  check(query: string): QueryCheck;
  /** The hover types of a query without an error. */
  check_spans(query: string): TypedSpan[] | null;
  schema(): SchemaDisplayNode[] | null;
  free(): void;
}

let glueImports = 0;

/** The URL of the next import of the glue at `baseUrl`: the first is `baseUrl`, each later one a fresh URL, so a new instance. */
export function glueImportUrl(baseUrl: string): string {
  const count = glueImports++;
  return count === 0 ? baseUrl : `${baseUrl}?rebuild=${count}`;
}

export interface GlueLoader {
  /** Imports the glue module as a new instance, never one imported before (see `glueImportUrl`). */
  importGlue(): Promise<NqlGlue>;
  /** Instantiates the glue's wasm. */
  instantiate(glue: NqlGlue): void | Promise<void>;
}

export interface CompilerRuntime {
  runQuery(query: string): RunResponse;
  /** Parses the query and builds its LQP without running it. */
  checkQuery(query: string): QueryCheck;
  /** The catalog's schema; null if it could not be described (including a trap while describing it). */
  schema: SchemaDisplayNode[] | null;
  /** Resolves once the compiler can run a query: at once, or after it has rebuilt itself after a trap. */
  ready(): Promise<void>;
}

export class WasmCompiler implements CompilerRuntime {
  schema: SchemaDisplayNode[] | null = null;
  private glue!: NqlGlue;
  private session!: NqlSession;
  private broken = false;
  private recovery: Promise<void> | null = null;

  private readonly loader: GlueLoader;
  private readonly catalogJson: string;

  // No parameter properties: Node strips types, and cannot compile those.
  private constructor(loader: GlueLoader, catalogJson: string) {
    this.loader = loader;
    this.catalogJson = catalogJson;
  }

  static async create(loader: GlueLoader, catalogJson: string): Promise<WasmCompiler> {
    const compiler = new WasmCompiler(loader, catalogJson);
    await compiler.start();
    return compiler;
  }

  /** The glue of the current instance. */
  get currentGlue(): NqlGlue {
    return this.glue;
  }

  /** True from a trap until the compiler has rebuilt itself. */
  get isBroken(): boolean {
    return this.broken;
  }

  /**
   * Runs a query. Throws if the run traps, or while the compiler rebuilds
   * itself after a trap. A trap while describing the run's optional facts
   * (plan graph, result type) leaves them out of the response.
   */
  runQuery(query: string): RunResponse {
    this.assertUsable();
    let run: RunResponse;
    try {
      run = this.session.run(query);
    } catch (error) {
      this.trapped(error);
      throw error;
    }
    if (!run.ok) return run;
    try {
      return { ...run, ...this.session.run_facts(query) };
    } catch (error) {
      this.trapped(error);
      return run;
    }
  }

  /** The check while typing is optional: after a trap it finds nothing, and a trap in the hover types leaves the error. */
  checkQuery(query: string): QueryCheck {
    if (this.broken) return { error: null, spans: null };
    let check: QueryCheck;
    try {
      check = this.session.check(query);
    } catch (error) {
      this.trapped(error);
      return { error: null, spans: null };
    }
    if (check.error !== null) return check;
    try {
      return { error: null, spans: this.session.check_spans(query) };
    } catch (error) {
      this.trapped(error);
      return { error: null, spans: null };
    }
  }

  /** Waits for a rebuild in progress; starts one if the last failed. */
  ready(): Promise<void> {
    if (!this.broken) return Promise.resolve();
    this.recovery ??= this.rebuild().finally(() => {
      this.recovery = null;
    });
    return this.recovery;
  }

  private assertUsable(): void {
    if (this.broken) throw new Error("The NQL runtime is restarting after an internal error.");
  }

  private trapped(error: unknown): void {
    console.error("The NQL runtime trapped; rebuilding it.", error);
    this.broken = true;
    this.ready().catch((failure: unknown) => console.error("Rebuilding the NQL runtime failed.", failure));
  }

  /** A new instance and session; if describing the schema traps, another new instance, without a schema. */
  private async start(describeSchema = true): Promise<void> {
    this.glue = await this.loader.importGlue();
    await this.loader.instantiate(this.glue);
    this.session = new this.glue.Session(this.catalogJson);
    this.schema = null;
    if (!describeSchema) return;
    try {
      this.schema = this.session.schema() ?? null;
    } catch (error) {
      console.error("Describing the NQL schema trapped; continuing without it.", error);
      await this.start(false);
    }
  }

  private async rebuild(): Promise<void> {
    await this.start();
    this.broken = false;
  }
}
