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
 * session over the same catalog.
 *
 * No runtime `@/` imports: Node loads this file directly.
 */

import type { QueryCheck, RunResponse, SchemaDisplayNode } from "@/lib/types";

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
  run(query: string): RunResponse;
  check(query: string): QueryCheck;
  schema(): SchemaDisplayNode[] | null;
  free(): void;
}

export interface GlueLoader {
  /** Imports the glue module; for `generation` > 0 a fresh instance of it, not the cached one. */
  importGlue(generation: number): Promise<NqlGlue>;
  /** Instantiates the glue's wasm. */
  instantiate(glue: NqlGlue): void | Promise<void>;
}

export interface CompilerRuntime {
  runQuery(query: string): RunResponse;
  /** Parses the query and builds its LQP without running it. */
  checkQuery(query: string): QueryCheck;
  /** The catalog's schema; null if it could not be described. */
  schema: SchemaDisplayNode[] | null;
  /** Resolves once the compiler can run a query: at once, or after it has rebuilt itself after a trap. */
  ready(): Promise<void>;
}

export class WasmCompiler implements CompilerRuntime {
  schema: SchemaDisplayNode[] | null = null;
  private glue!: NqlGlue;
  private session!: NqlSession;
  private generation = 0;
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

  /** Runs a query. Throws if it traps, or while the compiler rebuilds itself after a trap. */
  runQuery(query: string): RunResponse {
    this.assertUsable();
    try {
      return this.session.run(query);
    } catch (error) {
      this.trapped(error);
      throw error;
    }
  }

  /** The check while typing is optional: after a trap it finds nothing. */
  checkQuery(query: string): QueryCheck {
    if (this.broken) return { error: null, spans: null };
    try {
      return this.session.check(query);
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

  private async start(): Promise<void> {
    this.glue = await this.loader.importGlue(this.generation);
    await this.loader.instantiate(this.glue);
    this.session = new this.glue.Session(this.catalogJson);
    this.schema = this.session.schema() ?? null;
  }

  private async rebuild(): Promise<void> {
    this.generation += 1;
    await this.start();
    this.broken = false;
  }
}
