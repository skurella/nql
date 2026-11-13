import Link from "next/link";

import Nav from "@/components/Nav";
import NqlCode from "@/components/NqlCode";
import { SUPPORTED_EXAMPLES, PLANNED_EXAMPLES, type FeatureExample } from "@/lib/languageExamples";

function tryLink(query: string) {
  return `/playground?q=${encodeURIComponent(query)}`;
}

function ExampleCard({ ex, tryable }: { ex: FeatureExample; tryable: boolean }) {
  return (
    <div className="ovCard">
      <pre className="ovPre"><NqlCode code={ex.query} /></pre>
      <div className="ovCardFooter">
        {ex.comment ? <span className="ovComment">{ex.comment}</span> : <span />}
        {tryable && (
          <Link className="ovTryBtn" href={tryLink(ex.query)}>
            Try &rarr;
          </Link>
        )}
      </div>
    </div>
  );
}

function ExampleGrid({ name, tryable }: { name: string; tryable: boolean }) {
  const map = tryable ? SUPPORTED_EXAMPLES : PLANNED_EXAMPLES;
  const examples = map[name] ?? [];
  return (
    <div className="ovExamples">
      {examples.map((ex: FeatureExample, i: number) => <ExampleCard key={i} ex={ex} tryable={tryable} />)}
    </div>
  );
}

function FeatureBlock({ name, children, tryable }: { name: string; children: React.ReactNode; tryable: boolean }) {
  return (
    <div className="ovFeature">
      <div className="ovFeatureHeader">
        <h3 className="ovFeatureName">{name}</h3>
        {children}
      </div>
      <ExampleGrid name={name} tryable={tryable} />
    </div>
  );
}

export default function LanguagePage() {
  return (
    <div>
      <Nav />

      <main>
        {/* ── Supported ────────────────────────────────────────────── */}
        <section className="section">
          <div className="wrap">
            <span className="eyebrow">Currently implemented</span>
            <h2 className="sectionTitle">A small core that composes.</h2>
            <p className="lead">
              Every operation has a precise input/output type. They chain naturally.
              Click <strong>Try &rarr;</strong> to run any example in the playground.
            </p>
            <div className="ovList">

              {/* Type system reference */}
              <div className="ovFeature">
                <div className="ovFeatureHeader">
                  <h3 className="ovFeatureName">Structural type system</h3>
                  <p className="prose">
                    Every expression has a statically-known type. The annotator catches
                    field-not-found errors, type mismatches, and scope violations before
                    any execution begins.
                  </p>
                </div>
                <div style={{ border: "1px solid var(--line)", borderRadius: "var(--r)", overflow: "hidden" }}>
                  <table className="typeTable">
                    <thead><tr><th>Type</th><th>Description</th></tr></thead>
                    <tbody>
                      <tr><td>int</td><td>Integer</td></tr>
                      <tr><td>float</td><td>Floating-point</td></tr>
                      <tr><td>text</td><td>String</td></tr>
                      <tr><td>bool</td><td>Boolean</td></tr>
                      <tr><td>struct(&hellip;)</td><td>Record with named typed fields</td></tr>
                      <tr><td>table(&hellip;)</td><td>At the logical level, an array of <code>struct</code>s</td></tr>
                    </tbody>
                  </table>
                </div>
              </div>

              <FeatureBlock name="Scalar expressions" tryable>
                <p className="prose">
                  Integers, floats, text strings, booleans. Arithmetic, comparisons, boolean
                  logic, and unary negation. All operand types are statically checked.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Struct literals" tryable>
                <p className="prose">
                  A struct literal is a value, not a row. Fields can reference earlier siblings
                  by name&mdash;scope grows left-to-right, deterministically. Nesting is unlimited.
                </p>
                <p className="prose">
                  The type annotator resolves every name before execution. A forward reference is
                  a compile error. Each field is in scope only for fields that follow it.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Table scan and projection" tryable>
                <p className="prose">
                  Named tables are accessible as bare names. The <code>{".{}"}</code> operator
                  transforms any value per-row: items can be a bare name (shorthand for <code>name: name</code>),
                  a <code>name: expr</code> computed field, or <code>*</code> for all fields
                  not yet emitted.
                </p>
                <p className="prose">
                  Both the input frame and the growing output frame are in scope while computing
                  fields&mdash;so a later field can reference one you just defined.
                </p>
                <p className="prose">
                  Scope does not cross projection boundaries. <code>{"{"}<wbr />x:1{"}"}<wbr />.{"{"}<wbr />a:x+1{"}"}<wbr />.{"{"}<wbr />b:x{"}"}</code> is
                  a compile error&mdash;<code>x</code> isn&rsquo;t visible past the first projection.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Filter" tryable>
                <p className="prose">
                  Filter rows with <code>[condition]</code>. Conditions are boolean expressions
                  over the current row&rsquo;s fields. Filters can reference computed fields and
                  nest at any depth.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Nested tables" tryable>
                <p className="prose">
                  A table field can itself be a table. Access it with dot notation. Projection
                  applies at the nested level. Inner projections can reference fields from outer
                  scopes.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Aggregates" tryable>
                <p className="prose">
                  <code>count()</code>, <code>sum()</code>, <code>avg()</code>, <code>min()</code>,{" "}
                  <code>max()</code>, <code>any()</code>, <code>all()</code> applied to tables or
                  table-typed fields. An aggregate reads every nested level beneath its enclosing
                  row: one value overall at top level, one per row inside a projection or filter.
                  Filter before aggregating.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Group by" tryable>
                <p className="prose">
                  <code>group(rows, by: {"{"}key{"}"})</code> partitions rows. Each group becomes{" "}
                  <code>{"{"}<wbr />key, value: table(non_key_rows){"}"}</code>. Aggregate inside
                  the group, or project the <code>value</code> table.
                </p>
              </FeatureBlock>

            </div>
          </div>
        </section>

        <div className="rule" />

        {/* ── Planned ──────────────────────────────────────────────── */}
        <section className="section" style={{ background: "var(--surface-2)" }}>
          <div className="wrap">
            <span className="eyebrow">Roadmap</span>
            <h2 className="sectionTitle">Planned features.</h2>
            <p className="lead">
              These are designed and specified but not yet implemented in the interpreter.
            </p>
            <div className="ovList">

              <FeatureBlock name="Ordering and slicing" tryable={false}>
                <p className="prose">
                  <code>sort(x, by: key)</code> produces an <code>ordered_table</code>&mdash;a
                  first-class type that statically gates order-dependent operations like slicing.
                  Wrap a key in <code>desc()</code> to sort in descending order.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Nullability" tryable={false}>
                <p className="prose">
                  Non-nullable by default. <code>T?</code> marks a nullable type. Null propagates
                  automatically through any expression. Resolution is always deliberate.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Union" tryable={false}>
                <p className="prose">
                  <code>union(a, b)</code> combines tables, keeping duplicates. Pass{" "}
                  <code>unique: true</code> to drop them.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Flatten (lateral unnest)" tryable={false}>
                <p className="prose">
                  <code>flatten(x, nested_table)</code> laterally unnests a nested table, propagating
                  outer fields into each inner row. Enables the window function pattern without
                  frame clause syntax.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Prefix and running totals" tryable={false}>
                <p className="prose">
                  <code>prefix(x, of: v, into: {"{"}&hellip;{"}"})</code> collects <code>v</code> from
                  the first row up to and including each row, and <code>into</code> reduces that list
                  to fields added to the row. <code>of</code> defaults to the row itself,{" "}
                  <code>into</code> to <code>{"{"}value: it{"}"}</code>.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Recursive traversal" tryable={false}>
                <p className="prose">
                  <code>recurse(start, step)</code> applies a step function repeatedly from a
                  starting node, always producing an <code>ordered_table</code>. Supports BFS/DFS,
                  depth annotation, and cycle detection.
                </p>
              </FeatureBlock>

              <FeatureBlock name="Naming values" tryable={false}>
                <p className="prose">
                  <code>x | name =&gt; body</code>{" "}names a value for the body, making it
                  referenceable inside nested scopes.
                </p>
              </FeatureBlock>

            </div>
          </div>
        </section>
      </main>

      <footer className="footer">
        <div className="footerInner">
          <div className="footerLogo">nql</div>
          <div className="footerLinks">
            <a href="https://github.com/skurella/nql" target="_blank" rel="noopener noreferrer">GitHub</a>
            <a href="/language">Language</a>
            <a href="/playground">Playground</a>
          </div>
        </div>
      </footer>
    </div>
  );
}
