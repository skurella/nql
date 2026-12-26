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
      A table is a list of structs. <code>.name</code> reaches into every element. A path through
      nested lists keeps the nesting: one list of statuses per customer, not one long list.
    </p>
  ),
  inside: (
    <p className="prose">
      <code>x.{"{"}&hellip;{"}"}</code> replaces each element of <code>x</code> with a struct
      defined in the braces. The struct can access the element it replaces as well as fields of
      all structs it&rsquo;s nested in. Some field names can be inferred: a bare
      name <code>{"{"}status{"}"}</code> is short for <code>{"{"}status: status{"}"}</code>.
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
      and <code>all</code> reduce a list of booleans, here one per order. Like any step, a filter
      applies to what the step on its left gives for each element: here, each order&rsquo;s
      items. <code>any</code> of a list literal compared with a value tests membership.
    </p>
  ),
  "outer-names": (
    <p className="prose">
      Inside nested structs, names from the outer structs stay visible: each outer
      element&rsquo;s fields and the fields defined before it. An inner name shadows an outer
      one. Here, items have their own <code>name</code>, so the customer&rsquo;s name is given an
      alias.
    </p>
  ),
  aggregates: (
    <p className="prose">
      Aggregating functions reduce the elements of a list to a single value. On a nested list
      those elements are lists: <code>count</code> counts them, and other aggregates
      need <code>flatten</code> first to reach the values inside. The resulting granularity
      depends on where the function is invoked: a single
      value for the entire catalog when called at the top level, a value per customer
      inside <code>customers.{"{"}&hellip;{"}"}</code>, and per order
      inside <code>orders.{"{"}&hellip;{"}"}</code>. <code>single</code> gives the one element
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
      To keep a field of an outer row, such as each customer&rsquo;s <code>country</code>, pick
      it up in the inner rows before flattening.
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
      <code>quantity::list(text)</code> converts the whole list of quantities, not each one. Text
      converts to numbers and booleans. A <code>dynamic</code> value, such as one read from JSON,
      describes itself; a cast to a <code>struct</code> type gives it a type, with no value for a
      field it lacks.
    </p>
  ),
  sorting: (
    <p className="prose">
      <code>sort(x, by: key)</code> orders a list, and <code>desc</code> turns a key around.{" "}
      <code>x[0]</code> is the first element, <code>x[-1]</code> the last, and{" "}
      <code>x[a:b]</code> a range, as in Python. <code>distinct</code> keeps the first of each
      value; <code>union</code> and <code>union_all</code> join two lists, with and without
      dropping repeats.
    </p>
  ),
  "text-and-dates": (
    <p className="prose">
      Functions such as <code>split</code>, <code>concat</code>, <code>upper</code> and{" "}
      <code>slice</code> work on text, one value per element. Text that holds a date casts
      to <code>date</code> or <code>timestamp</code>, which <code>truncate</code>,{" "}
      <code>month</code> and the other time functions take.
    </p>
  ),
  recursion: (
    <p className="prose">
      <code>recurse(start, step)</code> applies <code>step</code> to everything it reaches, and
      gives each value once, breadth first. Here, numbers doubled and tripled up to two steps,
      then the customers connected to Alice by a shared country.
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
