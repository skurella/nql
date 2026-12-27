import type { ReactNode } from "react";

import { SchemaTree } from "@/components/SchemaPanel";
import TourExample from "@/components/TourExample";
import { TOUR_SCHEMA, TOUR_STEPS } from "@/lib/tourExamples";

// The prose of each step; the queries and their recorded results live in
// lib/tourExamples.json.
const PROSE: Record<string, ReactNode> = {
  values: (
    <p className="prose">
      Values are integers, floats, text, booleans, structs and lists, and every expression has a
      type known before it runs. A struct literal names its fields; a field can use the fields
      before it. A list literal holds values of one type, in brackets.
    </p>
  ),
  paths: (
    <p className="prose">
      A table is a list of structs. <code>x.name</code> reads a field of one struct,
      and <code>xs-&gt;name</code> reads it from every struct in a list. If the field is itself a
      list, those lists are concatenated: <code>customers-&gt;orders</code> is one list of all
      orders. Brackets keep a separate list for each
      customer: <code>customers-&gt;[orders-&gt;status]</code>.
    </p>
  ),
  inside: (
    <p className="prose">
      <code>xs-&gt;{"{"}&hellip;{"}"}</code> replaces each element of a list with the struct
      defined in the braces. <code>x.{"{"}&hellip;{"}"}</code> does the same for a single
      value. The struct can access the value it replaces as well as fields of
      all structs it&rsquo;s nested in. Some field names can be inferred: a bare
      name <code>{"{"}status{"}"}</code> is short for <code>{"{"}status: status{"}"}</code>.
    </p>
  ),
  "value-projection": (
    <p className="prose">
      <code>xs-&gt;(&hellip;)</code> and <code>x.(&hellip;)</code> do the same with any expression
      instead of a struct. As with a field, <code>-&gt;</code> concatenates the results if they are
      lists.
    </p>
  ),
  filters: (
    <p className="prose">
      <code>x[condition]</code> keeps the elements for which the condition holds. <code>any</code>{" "}
      and <code>all</code> reduce a list of booleans, here one per order. A filter after a path
      applies to the whole list the path
      gives: <code>customers-&gt;orders-&gt;items[price &gt; 50]</code> filters the items of all
      orders. <code>any</code> of a list literal compared with a value tests membership.
    </p>
  ),
  "outer-names": (
    <p className="prose">
      Inside nested structs, names from the outer structs stay visible: each outer
      element&rsquo;s fields and the fields defined before it. An inner name shadows an outer
      one. Here, items have their own <code>name</code>, so the first query gives the
      customer&rsquo;s name an alias. In the second, <code>c =&gt;</code> names the customer
      itself, so <code>c.name</code> reaches its name from inside the items.
    </p>
  ),
  aggregates: (
    <p className="prose">
      Aggregating functions reduce the elements of a list to a single value. How many values you
      get depends on where the function is called: one for the entire catalog at the top level,
      and one per customer
      inside <code>customers-&gt;{"{"}&hellip;{"}"}</code>. <code>single</code> gives the one element
      of a list, and fails unless there is exactly one: a lookup by key gives the customer, not
      a list of one customer.
    </p>
  ),
  group: (
    <p className="prose">
      <code>group(x, by: {"{"}&hellip;{"}"})</code> partitions a table&rsquo;s rows by a provided
      grouping key. The table it returns contains one row per distinct key, holding the
      key&rsquo;s fields, and <code>value</code>, a nested table with the input data belonging
      to each key.
      The grouping key can be an arbitrary projection.
      Passing <code>into: {"{"}&hellip;{"}"}</code> applies a projection on each
      group&rsquo;s <code>value</code>, with the key&rsquo;s fields in scope.
      Inside <code>into</code>, the values collected for a given key are denoted by{" "}
      <code>it</code>, unless an explicit binding <code>{"{"}o =&gt; ...{"}"}</code> is provided,
      in which case <code>o</code> remains reachable from a nested element, where{" "}
      <code>it</code> would denote <em>that</em> element&rsquo;s own row.
    </p>
  ),
  flatten: (
    <p className="prose">
      <code>flatten(x)</code> turns a nested list into one flat list, however deep the nesting.
      Paths rarely need it, since each <code>-&gt;</code> already concatenates one level of lists. To
      give each item its customer&rsquo;s <code>country</code>, put the rest of the path in
      parentheses: inside <code>customers-&gt;(&hellip;)</code>, the customer&rsquo;s fields stay
      visible.
    </p>
  ),
  pipe: (
    <p className="prose">
      In <code>x | e</code>, <code>e</code> can reference the result of <code>x</code>. It&rsquo;s
      purely syntactic sugar. <code>count(x)</code> and <code>x | count(it)</code> are the same.
    </p>
  ),
  optional: (
    <p className="prose">
      A type ending in <code>?</code> is optional: <code>phone</code> is <code>text?</code>, so a
      customer may have no phone. Operators other than <code>and</code> and <code>or</code> give no
      value where an operand has none, and so does a step (<code>.f</code>, <code>.{"{"}&hellip;{"}"}</code>,{" "}
      <code>.(&hellip;)</code> or a filter) on a value that has none, and an aggregate,{" "}
      <code>group</code> or <code>flatten</code> of a list that has none. <code>min</code>,{" "}
      <code>max</code> and <code>avg</code> of an empty list give no value. <code>x ?? y</code> takes{" "}
      <code>y</code> where <code>x</code> has no value, <code>has_value(x)</code> tests whether it
      has one, and <code>x!</code> asserts that it does.
    </p>
  ),
  casts: (
    <p className="prose">
      <code>x::T</code> converts a value to type <code>T</code>, here <code>quantity</code> to{" "}
      <code>text</code>. <code>x::?T</code> gives null where <code>x</code> does not convert:{" "}
      <code>9.5::?int</code> has a fraction, so it is null. The target names the whole value, so{" "}
      <code>quantity::list(text)</code> converts the whole list of quantities, not each one.
    </p>
  ),
  together: (
    <p className="prose">
      Each aggregate reduces its own path, so nothing is multiplied by a join: no cross-product,
      no subqueries. <code>--</code> starts a comment that runs to the end of the line.
    </p>
  ),
};

export default function LanguageTour() {
  return (
    <div className="ovList tour">
      <div className="ovFeature">
        <div className="ovFeatureHeader">
          <h3 className="ovFeatureName">The sample data</h3>
          <p className="prose">
            Every example runs against this catalog: customers, their orders, and each
            order&rsquo;s items and shipments. <code>[]</code> marks a list. NQL was built for working
            with nested data.
          </p>
        </div>
        <div className="tourSchema">
          <SchemaTree nodes={TOUR_SCHEMA} folded />
        </div>
      </div>
      {TOUR_STEPS.map((step, i) => (
        <div key={step.id} id={step.id} className="ovFeature tourStep">
          <div className="ovFeatureHeader">
            <h3 className="ovFeatureName">
              <span className="tourStepNum">{i + 1}</span>
              {step.title}
            </h3>
            {PROSE[step.id]}
          </div>
          <div className="tourExamples">
            {step.examples.map((example) => (
              <TourExample key={example.query} example={example} />
            ))}
          </div>
        </div>
      ))}
    </div>
  );
}
