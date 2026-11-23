"use client";

import { type ReactNode, useId, useState } from "react";

import type { SchemaDisplayNode } from "@/lib/types";

interface Props {
  status: "loading" | "ready" | "unavailable";
  schema: SchemaDisplayNode[] | null;
}

/**
 * The sample catalog as a tree, fully expanded. Beside the editor and as
 * tall as it on wide screens; below 960px a collapsed bar that the user opens
 * (CSS decides which, so there is no hydration flip).
 */
export default function SchemaPanel({ status, schema }: Props) {
  const [open, setOpen] = useState(false);
  const bodyId = useId();

  return (
    <section className={"pgSchema" + (open ? " open" : "")} aria-label="Schema">
      <div className="pgSchemaHeading">schema</div>
      <button
        type="button"
        className="pgSchemaToggle"
        aria-expanded={open}
        aria-controls={bodyId}
        onClick={() => setOpen((value) => !value)}
      >
        <Chevron />
        schema
      </button>
      <div id={bodyId} className="pgSchemaBody">
        {status === "ready" && schema ? (
          <SchemaTree nodes={schema} />
        ) : (
          <p className="pgSchemaHint">
            {status === "loading" ? <>Loading schema&hellip;</> : "Schema unavailable."}
          </p>
        )}
      </div>
    </section>
  );
}

/** A type, by default with one `[]` per level of list and `?` where a value may be null: `struct[]`, `int?[]?`. */
type RenderType = (node: SchemaDisplayNode) => ReactNode;

export const listBrackets: RenderType = (node) =>
  node.type + (node.optional ? "?" : "") + node.axes.map((axis) => (axis.optional ? "[]?" : "[]")).join("");

/** A tree of fields and their types. The plan graph reuses it, drawing each alignment as a chip inside its `[]`. */
export function SchemaTree({
  nodes,
  renderType = listBrackets,
  folded = false,
}: {
  nodes: SchemaDisplayNode[];
  renderType?: RenderType;
  /** Start these nodes folded; their descendants still start expanded. */
  folded?: boolean;
}) {
  return (
    <ul className="pgSchemaTree">
      {nodes.map((node) => (
        <SchemaItem key={node.name} node={node} renderType={renderType} folded={folded} />
      ))}
    </ul>
  );
}

function SchemaItem({
  node,
  renderType,
  folded,
}: {
  node: SchemaDisplayNode;
  renderType: RenderType;
  folded: boolean;
}) {
  const [expanded, setExpanded] = useState(!folded);
  const fields = node.fields;

  return (
    <li>
      <div className="pgSchemaRow">
        {fields ? (
          <button
            type="button"
            className="pgSchemaTwisty"
            aria-expanded={expanded}
            aria-label={`${node.name} fields`}
            onClick={() => setExpanded((value) => !value)}
          >
            <Chevron />
          </button>
        ) : (
          <span className="pgSchemaTwisty" aria-hidden="true" />
        )}
        <span className="pgSchemaName">{node.name}</span>
        <span className="pgSchemaType">{renderType(node)}</span>
      </div>
      {fields && expanded ? <SchemaTree nodes={fields} renderType={renderType} /> : null}
    </li>
  );
}

function Chevron() {
  return (
    <svg className="pgSchemaChevron" width="8" height="8" viewBox="0 0 8 8" fill="currentColor" aria-hidden="true">
      <path d="M2 1l4 3-4 3V1z" />
    </svg>
  );
}
