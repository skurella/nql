"use client";

import { useId, useState } from "react";

import type { SchemaNode } from "@/lib/types";

interface Props {
  status: "loading" | "ready" | "unavailable";
  schema: SchemaNode[] | null;
  onPick: (name: string) => void;
}

/**
 * The sample catalog as a tree. A sidebar on wide screens; below 960px a
 * collapsed bar that the user opens (CSS decides which, so there is no
 * hydration flip).
 */
export default function SchemaPanel({ status, schema, onPick }: Props) {
  const [open, setOpen] = useState(false);
  const bodyId = useId();

  return (
    <section className={"pgSchema" + (open ? " open" : "")} aria-label="Sample schema">
      <div className="pgSchemaHeading">sample schema</div>
      <button
        type="button"
        className="pgSchemaToggle"
        aria-expanded={open}
        aria-controls={bodyId}
        onClick={() => setOpen((value) => !value)}
      >
        <Chevron />
        sample schema
      </button>
      <div id={bodyId} className="pgSchemaBody">
        {status === "ready" && schema ? (
          <>
            <SchemaTree nodes={schema} depth={0} onPick={onPick} />
            <p className="pgSchemaHint">Click a name to insert it.</p>
          </>
        ) : (
          <p className="pgSchemaHint">
            {status === "loading" ? <>Loading schema&hellip;</> : "Schema unavailable."}
          </p>
        )}
      </div>
    </section>
  );
}

function SchemaTree({ nodes, depth, onPick }: { nodes: SchemaNode[]; depth: number; onPick: (name: string) => void }) {
  return (
    <ul className="pgSchemaTree">
      {nodes.map((node) => (
        <SchemaItem key={node.name} node={node} depth={depth} onPick={onPick} />
      ))}
    </ul>
  );
}

function SchemaItem({ node, depth, onPick }: { node: SchemaNode; depth: number; onPick: (name: string) => void }) {
  const [expanded, setExpanded] = useState(depth === 0);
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
        <button
          type="button"
          className="pgSchemaName"
          title={`Insert ${node.name}`}
          onClick={() => onPick(node.name)}
        >
          {node.name}
        </button>
        <span className="pgSchemaType">{node.type}</span>
      </div>
      {fields && expanded ? <SchemaTree nodes={fields} depth={depth + 1} onPick={onPick} /> : null}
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
