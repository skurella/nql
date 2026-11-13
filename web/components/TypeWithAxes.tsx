import type { SchemaDisplayNode } from "@/lib/types";

const AXIS_COLOURS = 8;

/** The colour class index (`axis0`…`axis7`) for an alignment name, so each
 * alignment keeps one colour wherever it is shown. */
export function axisColour(name: string): number {
  let n = 0;
  for (const ch of name) n = n * 26 + (ch.charCodeAt(0) - 64);
  return (n - 1) % AXIS_COLOURS;
}

/** A type with one `[]` per level of list, each holding its alignment as a chip: `struct[E][B]`. */
export function TypeWithAxes({ node }: { node: SchemaDisplayNode }) {
  return (
    <span className="pgPlanTypeAxes">
      {node.type}
      {node.axes.map((name, i) => (
        <span key={i}>
          [<span className={`pgPlanChip axis${axisColour(name)}`}>{name}</span>]
        </span>
      ))}
    </span>
  );
}

/** `TypeWithAxes` as a `SchemaTree` type renderer. */
export const renderTypeWithAxes = (node: SchemaDisplayNode) => <TypeWithAxes node={node} />;
