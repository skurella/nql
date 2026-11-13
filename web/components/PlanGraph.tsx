"use client";

import { useEffect, useLayoutEffect, useRef, useState } from "react";

import type { PlanGraph as PlanGraphData, PlanGraphEdge, PlanGraphNode } from "@/lib/types";

// Sizes in SVG units; text is DM Mono at FONT px, so width follows the character count.
const FONT = 12;
const CHAR = FONT * 0.6;
const PAD_X = 10;
const NODE_H = 30;
const ID_D = 18;
const ID_GAP = 7;
const MAX_CHARS = 48;
const LABEL_FONT = 10.5;
const LABEL_CHAR = LABEL_FONT * 0.6;
const RESULT_W = 72;
const RESULT_H = 26;
const RESULT_KEY = "result";
// Fitting never shrinks text below ~9px; the zoom-out button goes further.
const FIT_MIN_ZOOM = 0.75;
const MIN_ZOOM = 0.3;
const MAX_ZOOM = 2;

// Node colour by role in the plan: where data comes from, how it is read,
// what assembles it, what selects or reshapes it, and what computes on it.
const KIND_CATEGORY: Record<string, string> = {
  scan: "source",
  literal: "source",
  field_access: "access",
  projection: "assemble",
  group: "assemble",
  filter: "select",
  lift: "reshape",
  binary_expr: "compute",
  unary_expr: "compute",
  aggregate: "compute",
};

// Consumers whose input slots are not self-explanatory get their role on the edge.
const ROLE_KINDS = new Set(["projection", "lift", "filter", "group", "binary_expr"]);

interface LaidOutNode {
  node: PlanGraphNode;
  x: number;
  y: number;
  width: number;
  text: string;
}

interface LaidOutEdge {
  shape: boolean;
  points: { x: number; y: number }[];
  label: { text: string; x: number; y: number } | null;
}

interface Layout {
  width: number;
  height: number;
  nodes: LaidOutNode[];
  result: { x: number; y: number };
  edges: LaidOutEdge[];
}

function nodeText(node: PlanGraphNode): string {
  const text = node.detail !== undefined ? `${node.kind} ${node.detail}` : node.kind;
  return text.length > MAX_CHARS ? text.slice(0, MAX_CHARS - 1) + "…" : text;
}

/** An edge carries its producer's value, so it is labelled with the producer's cardinality. */
function edgeLabel(role: string | null, producer: PlanGraphNode): string | null {
  const axes = producer.cardinality === "()" ? null : `@ ${producer.cardinality}`;
  if (role && axes) return `${role} ${axes}`;
  return role ?? axes;
}

function labelSize(text: string) {
  return { width: text.length * LABEL_CHAR + 6, height: LABEL_FONT + 4 };
}

async function computeLayout(graph: PlanGraphData): Promise<Layout> {
  const { default: dagre } = await import("@dagrejs/dagre");
  const g = new dagre.graphlib.Graph({ multigraph: true });
  g.setGraph({ rankdir: "TB", nodesep: 24, ranksep: 34, edgesep: 12, marginx: 12, marginy: 12 });
  g.setDefaultEdgeLabel(() => ({}));

  const byId = new Map(graph.nodes.map((n) => [n.id, n]));
  for (const node of graph.nodes) {
    const width = PAD_X + ID_D + ID_GAP + nodeText(node).length * CHAR + PAD_X;
    g.setNode(String(node.id), { width, height: NODE_H });
  }
  g.setNode(RESULT_KEY, { width: RESULT_W, height: RESULT_H });

  type Pending = { v: string; w: string; name: string; shape: boolean; label: string | null };
  const pending: Pending[] = graph.edges.map((edge: PlanGraphEdge, i) => {
    const producer = byId.get(edge.source)!;
    const consumer = byId.get(edge.target)!;
    const role = ROLE_KINDS.has(consumer.kind) ? edge.role : null;
    return {
      v: String(edge.source),
      w: String(edge.target),
      name: String(i),
      shape: edge.shape === true,
      label: edgeLabel(role, producer),
    };
  });
  pending.push({
    v: String(graph.root),
    w: RESULT_KEY,
    name: RESULT_KEY,
    shape: false,
    label: edgeLabel(null, byId.get(graph.root)!),
  });
  for (const e of pending) {
    g.setEdge(e.v, e.w, e.label ? { ...labelSize(e.label), labelpos: "c" } : {}, e.name);
  }

  dagre.layout(g);

  const nodes = graph.nodes.map((node) => {
    const n = g.node(String(node.id));
    return { node, x: n.x ?? 0, y: n.y ?? 0, width: n.width, text: nodeText(node) };
  });
  const r = g.node(RESULT_KEY);
  const edges = pending.map((p) => {
    const e = g.edge({ v: p.v, w: p.w, name: p.name });
    return {
      shape: p.shape,
      points: e.points ?? [],
      label: p.label && e.x !== undefined && e.y !== undefined ? { text: p.label, x: e.x, y: e.y } : null,
    };
  });
  const label = g.graph();
  return {
    width: label.width ?? 0,
    height: label.height ?? 0,
    nodes,
    result: { x: r.x ?? 0, y: r.y ?? 0 },
    edges,
  };
}

/** A B-spline through dagre's control points (the same curve as d3's curveBasis). */
function splinePath(points: { x: number; y: number }[]): string {
  if (points.length === 0) return "";
  const p = points;
  if (p.length < 3) return `M${p[0].x},${p[0].y}` + p.slice(1).map((q) => `L${q.x},${q.y}`).join("");
  let d = `M${p[0].x},${p[0].y}L${(5 * p[0].x + p[1].x) / 6},${(5 * p[0].y + p[1].y) / 6}`;
  for (let i = 1; i < p.length - 1; i++) {
    const a = p[i - 1];
    const b = p[i];
    const c = p[i + 1];
    d +=
      `C${(2 * a.x + b.x) / 3},${(2 * a.y + b.y) / 3}` +
      ` ${(a.x + 2 * b.x) / 3},${(a.y + 2 * b.y) / 3}` +
      ` ${(a.x + 4 * b.x + c.x) / 6},${(a.y + 4 * b.y + c.y) / 6}`;
  }
  const a = p[p.length - 2];
  const b = p[p.length - 1];
  d += `C${(2 * a.x + b.x) / 3},${(2 * a.y + b.y) / 3} ${(a.x + 2 * b.x) / 3},${(a.y + 2 * b.y) / 3} ${b.x},${b.y}`;
  return d;
}

export default function PlanGraph({ graph }: { graph: PlanGraphData }) {
  const [layout, setLayout] = useState<Layout | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [zoom, setZoom] = useState(1);
  const [selected, setSelected] = useState<number | null>(null);
  const scrollerRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    let cancelled = false;
    setError(null);
    computeLayout(graph).then(
      (next) => {
        if (!cancelled) setLayout(next);
      },
      (e: unknown) => {
        if (!cancelled) setError(e instanceof Error ? e.message : String(e));
      },
    );
    return () => {
      cancelled = true;
    };
  }, [graph]);

  function fitZoom(next: Layout): number {
    // clientWidth includes the scroller's 0.5rem padding on both sides.
    const available = (scrollerRef.current?.clientWidth ?? next.width) - 16;
    return Math.min(1, Math.max(FIT_MIN_ZOOM, available / Math.max(next.width, 1)));
  }

  // Fit a new layout to the panel width, then bring the result node into view.
  useLayoutEffect(() => {
    if (!layout) return;
    const z = fitZoom(layout);
    setZoom(z);
    const scroller = scrollerRef.current;
    if (scroller) {
      requestAnimationFrame(() => {
        scroller.scrollTop = scroller.scrollHeight;
        scroller.scrollLeft = layout.result.x * z - scroller.clientWidth / 2;
      });
    }
  }, [layout]);

  function toggle(id: number) {
    setSelected((s) => (s === id ? null : id));
  }

  if (error) return <pre className="pgPlanBody">Could not lay out the plan: {error}</pre>;
  if (!layout) return <div className="pgPlanGraphLoading">Laying out plan&hellip;</div>;

  const selectedNode = graph.nodes.find((n) => n.id === selected);

  return (
    <div className="pgPlanGraph">
      <div className="pgPlanZoom" role="group" aria-label="Zoom">
        <button onClick={() => setZoom((z) => Math.max(MIN_ZOOM, z / 1.25))} aria-label="Zoom out">
          &minus;
        </button>
        <button onClick={() => setZoom(fitZoom(layout))}>fit</button>
        <button onClick={() => setZoom((z) => Math.min(MAX_ZOOM, z * 1.25))} aria-label="Zoom in">
          +
        </button>
      </div>
      <div className="pgPlanScroller" ref={scrollerRef} tabIndex={0} role="region" aria-label="Query plan graph">
        <svg
          className="pgPlanSvg"
          width={layout.width * zoom}
          height={layout.height * zoom}
          viewBox={`0 0 ${layout.width} ${layout.height}`}
          onClick={(e) => {
            if (e.target === e.currentTarget) setSelected(null);
          }}
        >
          <defs>
            <marker id="pgPlanArrow" viewBox="0 0 8 8" refX="8" refY="4" markerWidth="7" markerHeight="7" orient="auto">
              <path className="pgPlanArrow" d="M0,0L8,4L0,8z" />
            </marker>
          </defs>
          {layout.edges.map(({ shape, points }, i) => (
            <path
              key={i}
              className={"pgPlanEdge" + (shape ? " shape" : "")}
              d={splinePath(points)}
              markerEnd="url(#pgPlanArrow)"
            />
          ))}
          {layout.edges.map(({ label }, i) =>
            label ? (
              <g key={i} className="pgPlanEdgeLabel">
                <rect
                  x={label.x - labelSize(label.text).width / 2}
                  y={label.y - labelSize(label.text).height / 2}
                  rx={3}
                  {...labelSize(label.text)}
                />
                <text x={label.x} y={label.y} fontSize={LABEL_FONT} textAnchor="middle" dominantBaseline="central">
                  {label.text}
                </text>
              </g>
            ) : null,
          )}
          {layout.nodes.map(({ node, x, y, width, text }) => {
            const left = x - width / 2;
            const top = y - NODE_H / 2;
            const idX = left + PAD_X + ID_D / 2;
            return (
              <g
                key={node.id}
                className={
                  `pgPlanNode ${KIND_CATEGORY[node.kind] ?? "other"}` + (selected === node.id ? " selected" : "")
                }
                tabIndex={0}
                role="button"
                aria-label={`${node.id}: ${node.kind}${node.detail !== undefined ? " " + node.detail : ""}`}
                aria-pressed={selected === node.id}
                onClick={() => toggle(node.id)}
                onKeyDown={(e) => {
                  // Leave Ctrl/Cmd+Enter to the playground's run shortcut.
                  if ((e.key === "Enter" && !e.metaKey && !e.ctrlKey) || e.key === " ") {
                    e.preventDefault();
                    toggle(node.id);
                  } else if (e.key === "Escape") {
                    setSelected(null);
                  }
                }}
              >
                <rect x={left} y={top} width={width} height={NODE_H} rx={5} />
                <circle className="pgPlanId" cx={idX} cy={y} r={ID_D / 2} />
                <text
                  className="pgPlanIdText"
                  x={idX}
                  y={y}
                  fontSize={node.id >= 100 ? FONT - 4 : node.id >= 10 ? FONT - 2 : FONT - 1}
                  textAnchor="middle"
                  dominantBaseline="central"
                >
                  {node.id}
                </text>
                <text className="pgPlanLabel" x={left + PAD_X + ID_D + ID_GAP} y={y} fontSize={FONT} dominantBaseline="central">
                  <tspan className="pgPlanKind">{node.kind}</tspan>
                  {text.length > node.kind.length ? (
                    <tspan className="pgPlanDetail">{text.slice(node.kind.length)}</tspan>
                  ) : null}
                </text>
              </g>
            );
          })}
          <g className="pgPlanResult">
            <rect
              x={layout.result.x - RESULT_W / 2}
              y={layout.result.y - RESULT_H / 2}
              width={RESULT_W}
              height={RESULT_H}
              rx={RESULT_H / 2}
            />
            <text x={layout.result.x} y={layout.result.y} fontSize={FONT} textAnchor="middle" dominantBaseline="central">
              result
            </text>
          </g>
        </svg>
      </div>
      {selectedNode ? (
        <div className="pgPlanSelected">
          <div>
            <span className="pgPlanSelectedId">{selectedNode.id}</span> {selectedNode.kind}
            {selectedNode.detail !== undefined ? " " + selectedNode.detail : ""}
          </div>
          <div className="pgPlanSelectedType">{selectedNode.type}</div>
        </div>
      ) : null}
    </div>
  );
}
