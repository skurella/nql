import type { SchemaDisplayNode } from "@/lib/types";

const ALIGNMENT_COLOURS = 8;

/** The colour class index (`alignment0`…`alignment7`) for an alignment name, so each
 * alignment keeps one colour wherever it is shown. */
export function alignmentColour(name: string): number {
  let n = 0;
  for (const ch of name) n = n * 26 + (ch.charCodeAt(0) - 64);
  return (n - 1) % ALIGNMENT_COLOURS;
}

/** A type with one `[]` per level of list, each holding its alignment as a chip, and `?` where a
 * value may be null: `struct[E][B]`, `int?[A]?`. */
export function TypeWithAlignments({ node }: { node: SchemaDisplayNode }) {
  return (
    <span className="pgPlanTypeAlignments">
      {node.type}
      {node.optional ? "?" : null}
      {node.axes.map((axis, i) => (
        <span key={i}>
          [<span className={`pgPlanChip alignment${alignmentColour(axis.alignment)}`}>{axis.alignment}</span>]
          {axis.optional ? "?" : null}
        </span>
      ))}
    </span>
  );
}

/** `TypeWithAlignments` as a `SchemaTree` type renderer. */
export const renderTypeWithAlignments = (node: SchemaDisplayNode) => <TypeWithAlignments node={node} />;
