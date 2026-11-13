import type { ReactNode } from "react";

import Link from "next/link";

import NqlCode from "@/components/NqlCode";
import ResultTable from "@/components/ResultTable";
import { SchemaTree } from "@/components/SchemaPanel";
import { playgroundHref } from "@/lib/playgroundLink";
import tour from "@/lib/tourExamples.json";
import type { SchemaDisplayNode } from "@/lib/types";

export type TourLayout = "stacked" | "side" | "toggle";

// The prose of each step; the queries and their recorded results live in
// lib/tourExamples.json, checked by tests/examples.test.mjs.
const PROSE: Record<string, ReactNode> = {
  values: (
    <p className="prose">
      Values are integers, floats, text, booleans, structs and lists, and every expression has a
      type known before it runs. A struct literal names its fields; a field can use the fields
      before it.
    </p>
  ),
  paths: (
    <p className="prose">
      A table is a list of structs. <code>.name</code> reaches into every element. A path through
      nested lists keeps the nesting: one list of statuses per customer, not one long list.
    </p>
  ),
  inside: (
    <p className="prose">
      <code>x.{"{"}&hellip;{"}"}</code> evaluates the braces inside each element of <code>x</code>{" "}
      and builds one struct per element. A bare name <code>{"{"}name{"}"}</code> is short
      for <code>{"{"}name: name{"}"}</code>. The next step sees only what the braces produced: in{" "}
      <code>{"{"}x: 2{"}"}.{"{"}z: x * 3{"}"}.{"{"}x{"}"}</code>, <code>x</code> is gone.
    </p>
  ),
  "value-projection": (
    <p className="prose">
      <code>x.(&hellip;)</code> does the same with any expression instead of a struct.
    </p>
  ),
  filters: (
    <p className="prose">
      <code>x[condition]</code> keeps the elements for which the condition holds. <code>any</code>{" "}
      and <code>all</code> reduce a list of booleans, here one per order.
    </p>
  ),
  it: (
    <p className="prose">
      <code>it</code> is the element itself, for lists of plain values rather than structs.
    </p>
  ),
  "outer-names": (
    <p className="prose">
      Inside nested braces the fields of enclosing elements stay visible, unless the inner element
      has a field of the same name. Items have their own <code>name</code>, so the customer&rsquo;s
      is stored first under another one.
    </p>
  ),
  aggregates: (
    <p className="prose">
      An aggregate reduces every list level it is given. Where it stands decides the grain: the
      whole catalog at the top level, each customer inside <code>customers.{"{"}&hellip;{"}"}</code>,
      each order inside <code>orders.{"{"}&hellip;{"}"}</code>.
    </p>
  ),
  group: (
    <p className="prose">
      <code>group(x, by: {"{"}&hellip;{"}"})</code> makes one row per distinct key, holding the
      key&rsquo;s fields and <code>value</code>, the elements of that group.
    </p>
  ),
  pipe: (
    <p className="prose">
      <code>x | e</code> evaluates <code>e</code> once, with <code>it</code> bound to the whole
      of <code>x</code>. <code>count(x)</code> and <code>x | count(it)</code> are the same; the pipe
      reads better in chains.
    </p>
  ),
  together: (
    <p className="prose">
      Each aggregate reduces its own path, so nothing is multiplied by a join: no cross-product,
      no subqueries.
    </p>
  ),
};

interface TourExample {
  query: string;
  result: unknown;
}

function TryLink({ query }: { query: string }) {
  return (
    <Link className="ovTryBtn" href={playgroundHref(query)}>
      Try &rarr;
    </Link>
  );
}

function Example({ example, layout }: { example: TourExample; layout: TourLayout }) {
  const query = <pre className="ovPre"><NqlCode code={example.query} /></pre>;
  const result = (
    <div className="tourResult">
      <ResultTable value={example.result} />
    </div>
  );
  if (layout === "toggle") {
    return (
      <div className="ovCard">
        {query}
        <details className="tourDetails">
          <summary className="ovCardFooter">
            <span className="ovComment">Result</span>
            <TryLink query={example.query} />
          </summary>
          {result}
        </details>
      </div>
    );
  }
  if (layout === "side") {
    return (
      <div className="ovCard tourSide">
        <div className="tourQuery">
          {query}
          <div className="ovCardFooter">
            <span />
            <TryLink query={example.query} />
          </div>
        </div>
        {result}
      </div>
    );
  }
  return (
    <div className="ovCard">
      <div className="tourQueryRow">
        {query}
        <TryLink query={example.query} />
      </div>
      {result}
    </div>
  );
}

export default function LanguageTour({ layout = "stacked" }: { layout?: TourLayout }) {
  return (
    <div className="ovList">
      <div className="ovFeature">
        <div className="ovFeatureHeader">
          <h3 className="ovFeatureName">The sample data</h3>
          <p className="prose">
            Every example runs against this catalog: customers, their orders, and each
            order&rsquo;s items and shipments. <code>[]</code> marks a list.
          </p>
        </div>
        <div className="tourSchema">
          <SchemaTree nodes={tour.schema as SchemaDisplayNode[]} />
        </div>
      </div>
      {tour.steps.map((step, i) => (
        <div key={step.id} id={step.id} className="ovFeature">
          <div className="ovFeatureHeader">
            <h3 className="ovFeatureName">
              <span className="tourStepNum">{i + 1}</span>
              {step.title}
            </h3>
            {PROSE[step.id]}
          </div>
          <div className="tourExamples">
            {step.examples.map((example) => (
              <Example key={example.query} example={example} layout={layout} />
            ))}
          </div>
        </div>
      ))}
    </div>
  );
}
