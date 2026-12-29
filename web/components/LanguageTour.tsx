import type { ReactNode } from "react";

import { SchemaTree } from "@/components/SchemaPanel";
import TourExample from "@/components/TourExample";
import { TOUR_PARTS, TOUR_SCHEMA } from "@/lib/tourExamples";

// The prose of each part and step; the queries, their SQL and their recorded
// results come from lib/tourExamples.ts.
const PART_PROSE: Record<string, ReactNode> = {
  "values-and-tables": (
    <p className="prose">
      Values, and the tables made of them. The SQL tab on an example shows the same query in
      PostgreSQL.
    </p>
  ),
  "nested-data": (
    <p className="prose">
      A customer holds orders, and an order holds items. These steps build up to one question:
      what is each customer worth?
    </p>
  ),
  "going-further": (
    <p className="prose">
      The rest of the building blocks.
    </p>
  ),
};

const PROSE: Record<string, ReactNode> = {
  values: (
    <p className="prose">
      A query is an expression, and running it gives its value. The simplest query is a number.
      Text, such as <code>"NL"</code>, and <code>true</code> and <code>false</code> are values too.
    </p>
  ),
  structs: (
    <p className="prose">
      A struct holds named fields. A field can use the fields before it,
      as <code>total</code> does here.
    </p>
  ),
  lists: (
    <p className="prose">
      A list holds values of one type. <code>max</code> takes a list and gives one value; so
      do <code>min</code>, <code>sum</code>, <code>avg</code> and <code>count</code>. Values nest,
      so a struct can hold a list.
    </p>
  ),
  tables: (
    <p className="prose">
      A table is a list of structs, and its name is already a query. Most examples from here on read this catalog: customers, their orders, and each order&rsquo;s items and
      shipments. <code>[]</code> marks a list. The SQL examples read the same data from four flat
      tables, joined by id.
    </p>
  ),
  fields: (
    <p className="prose">
      <code>xs-&gt;{"{"}&hellip;{"}"}</code> makes a struct from each element of the
      list <code>xs</code>. The element&rsquo;s fields are in scope inside the braces, and a
      bare <code>name</code> is short for <code>name: name</code>.
    </p>
  ),
  filters: (
    <p className="prose">
      <code>x[condition]</code> keeps the elements for which the condition holds. A query reads
      left to right: take the customers, keep those in the Netherlands, choose two fields.
      Where the elements are not structs, <code>it</code> is the current element: <code>[36, 38,
      40][it &gt; 36]</code>.
    </p>
  ),
  group: (
    <p className="prose">
      <code>group</code> collects the elements that share a key. <code>by:</code> gives the
      key, and <code>into:</code> says what to make of each group, whose elements
      are <code>it</code>. The key&rsquo;s fields come first in the result.
    </p>
  ),
  paths: (
    <p className="prose">
      <code>x.name</code> reads a field of one struct, and <code>xs-&gt;name</code> reads it from
      every struct in a list. If the field is itself a list, those lists are
      concatenated: <code>customers-&gt;orders</code> is one list of all
      orders. <code>xs-&gt;[&hellip;]</code> keeps each element&rsquo;s list whole:
      here, <code>customers-&gt;[orders-&gt;status]</code> gives one list of statuses per customer.
    </p>
  ),
  "per-element": (
    <p className="prose">
      <code>xs-&gt;(&hellip;)</code> evaluates any expression for each element.
      Inside, <code>orders</code> are the current customer&rsquo;s, so <code>count</code> gives one
      number per customer. A struct&rsquo;s fields work the same way.
    </p>
  ),
  totals: (
    <p className="prose">
      Now a path inside a struct. For each customer, take the items of all their orders, multiply
      each item&rsquo;s price by its quantity, and add up.
    </p>
  ),
  together: (
    <p className="prose">
      Shipping costs are in another nested list. Each total follows its own path, so neither
      affects the other, and a second total is one more line. <code>--</code> starts a comment.
    </p>
  ),
  "nested-filters": (
    <p className="prose">
      A condition can look into a nested list: <code>any</code> and <code>all</code> reduce a list
      of booleans, here one per order. A filter after a path applies to the whole list the path
      gives: here, the items of all orders.
    </p>
  ),
  "outer-names": (
    <p className="prose">
      Inside nested structs, the outer element&rsquo;s fields stay visible, but an inner name
      shadows an outer one. Items have their own <code>name</code>, so <code>name</code> inside
      them is the item&rsquo;s. <code>c =&gt;</code> names the customer itself,
      and <code>c.name</code> reaches its name from inside the items.
    </p>
  ),
  flatten: (
    <p className="prose">
      <code>flatten</code> turns a list of lists into one flat list, however deep the nesting.
      Paths rarely need it, since each <code>-&gt;</code> already concatenates one level of lists.
    </p>
  ),
  pipe: (
    <p className="prose">
      In <code>x | e</code>, <code>e</code> can use the result of <code>x</code> as <code>it</code>,
      so <code>x | count(it)</code> is <code>count(x)</code>, written in reading order. Here
      too <code>=&gt;</code> gives a name: inside its own rows, <code>big</code> is still the whole
      list, so each item can be compared with the total.
    </p>
  ),
  single: (
    <p className="prose">
      A filter always gives a list, even when only one element can match. <code>single</code> gives
      that element, and fails unless there is exactly one. The result is one struct, not a list, so
      its step starts with a dot.
    </p>
  ),
  optional: (
    <p className="prose">
      A type ending in <code>?</code> is optional: <code>phone</code> is <code>text?</code>, so a
      customer may have no phone, shown as <code>null</code>. <code>x ?? y</code> gives <code>y</code> where <code>x</code> has
      no value, <code>has_value(x)</code> tests whether it has one, and <code>x!</code> asserts that
      it does. Most operators give no value where an operand has none, and <code>min</code>,{" "}
      <code>max</code> and <code>avg</code> of an empty list give none either.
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
};

// The steps are numbered through all parts.
const STEP_IDS = TOUR_PARTS.flatMap((part) => part.steps.map((step) => step.id));

export default function LanguageTour() {
  return (
    <div className="ovList tour">
      {TOUR_PARTS.map((part) => (
        <section key={part.id} id={part.id} className="tourPart">
          <div>
            <h3 className="tourPartTitle">{part.title}</h3>
            {PART_PROSE[part.id]}
          </div>
          {part.steps.map((step) => (
            <div key={step.id} id={step.id} className="ovFeature tourStep">
              <div className="ovFeatureHeader">
                <h4 className="ovFeatureName">
                  <span className="tourStepNum">{STEP_IDS.indexOf(step.id) + 1}</span>
                  {step.title}
                </h4>
                {PROSE[step.id]}
              </div>
              <div className="tourExamples">
                {step.id === "tables" ? (
                  <div className="tourSchema">
                    <SchemaTree nodes={TOUR_SCHEMA} />
                  </div>
                ) : null}
                {step.examples.map((example) => (
                  <TourExample key={example.query} example={example} />
                ))}
              </div>
            </div>
          ))}
        </section>
      ))}
    </div>
  );
}
