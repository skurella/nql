"use client";

import { useEffect, useLayoutEffect, useRef, useState } from "react";

import type { PlanGraph as PlanGraphData, PlanGraphEdge, PlanGraphNode } from "@/lib/types";

// Sizes in SVG units; text is DM Mono at FONT px, so width follows the character count.
const FONT = 12;
const CHAR = FONT * 0.6;
const LINE = 16;
const PAD_X = 10;
const PAD_Y = 7;
const MAX_CHARS = 36;
const LABEL_FONT = 10.5;
// Fitting never shrinks text below ~9px; the zoom-out button goes further.
const FIT_MIN_ZOOM = 0.75;
const MIN_ZOOM = 0.3;
const MAX_ZOOM = 2;

// Consumers whose input slots are not self-explanatory get edge labels.
const LABELLED_KINDS = new Set(["projection", "lift", "filter", "group", "binary_expr"]);

interface LaidOutNode {
  node: PlanGraphNode;
  x: number;
  y: number;
  width: number;
  height: number;
  lines: string[];
  consumers: number;
}

interface LaidOutEdge {
  edge: PlanGraphEdge;
  points: { x: number; y: number }[];
  label: { text: string; x: number; y: number } | null;
}

interface Layout {
  width: number;
  height: number;
  nodes: LaidOutNode[];
  edges: LaidOutEdge[];
}

function truncate(text: string): string {
  return text.length > MAX_CHARS ? text.slice(0, MAX_CHARS - 1) + "\u2026" : text;
}

function nodeLines(node: PlanGraphNode): string[] {
  const lines = [`%${node.id} ${node.kind}`];
  if (node.detail !== undefined) lines.push(truncate(node.detail));
  lines.push(truncate(node.type));
  return lines;
}

function badgeText(consumers: number): string {
  return `\u00d7${consumers}`;
}

/** The node's full text-plan line, plus how often it is used when shared. */
function describe(node: PlanGraphNode, consumers: number): string {
  const detail = node.detail !== undefined ? " " + node.detail : "";
  const uses = consumers > 1 ? ` (used ${consumers} times)` : "";
  return `%${node.id} = ${node.kind}${detail} : ${node.type}${uses}`;
}

async function computeLayout(graph: PlanGraphData): Promise<Layout> {
  const { default: dagre } = await import("@dagrejs/dagre");
  const g = new dagre.graphlib.Graph({ multigraph: true });
  g.setGraph({ rankdir: "TB", nodesep: 24, ranksep: 36, edgesep: 12, marginx: 12, marginy: 12 });
  g.setDefaultEdgeLabel(() => ({}));

  const kindById = new Map(graph.nodes.map((n) => [n.id, n.kind]));
  const consumers = new Map<number, number>();
  for (const edge of graph.edges) {
    if (!edge.shape) consumers.set(edge.source, (consumers.get(edge.source) ?? 0) + 1);
  }

  for (const node of graph.nodes) {
    const lines = nodeLines(node);
    const shared = (consumers.get(node.id) ?? 0) > 1;
    const header = lines[0].length + (shared ? badgeText(consumers.get(node.id) ?? 0).length + 2 : 0);
    const chars = Math.max(header, ...lines.slice(1).map((l) => l.length));
    g.setNode(String(node.id), { width: chars * CHAR + 2 * PAD_X, height: lines.length * LINE + 2 * PAD_Y });
  }
  graph.edges.forEach((edge, i) => {
    const labelled = LABELLED_KINDS.has(kindById.get(edge.target) ?? "");
    g.setEdge(
      String(edge.source),
      String(edge.target),
      labelled
        ? { width: edge.role.length * LABEL_FONT * 0.6 + 6, height: LABEL_FONT + 4, labelpos: "c" }
        : {},
      String(i),
    );
  });

  dagre.layout(g);

  const nodes = graph.nodes.map((node) => {
    const n = g.node(String(node.id));
    return {
      node,
      x: n.x ?? 0,
      y: n.y ?? 0,
      width: n.width,
      height: n.height,
      lines: nodeLines(node),
      consumers: consumers.get(node.id) ?? 0,
    };
  });
  const edges = graph.edges.map((edge, i) => {
    const e = g.edge({ v: String(edge.source), w: String(edge.target), name: String(i) });
    const labelled = LABELLED_KINDS.has(kindById.get(edge.target) ?? "");
    return {
      edge,
      points: e.points ?? [],
      label: labelled && e.x !== undefined && e.y !== undefined ? { text: edge.role, x: e.x, y: e.y } : null,
    };
  });
  const label = g.graph();
  return { width: label.width ?? 0, height: label.height ?? 0, nodes, edges };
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
    const root = layout.nodes.find((n) => n.node.id === graph.root);
    const scroller = scrollerRef.current;
    if (root && scroller) {
      requestAnimationFrame(() => {
        scroller.scrollTop = scroller.scrollHeight;
        scroller.scrollLeft = root.x * z - scroller.clientWidth / 2;
      });
    }
  }, [layout, graph.root]);

  const selectedNode = layout?.nodes.find((n) => n.node.id === selected)?.node;
  const consumerCount = (id: number) => layout?.nodes.find((n) => n.node.id === id)?.consumers ?? 0;

  if (error) return <pre className="pgPlanBody">Could not lay out the plan: {error}</pre>;
  if (!layout) return <div className="pgPlanGraphLoading">Laying out plan&hellip;</div>;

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
          {layout.edges.map(({ edge, points }, i) => (
            <path
              key={i}
              className={"pgPlanEdge" + (edge.shape ? " shape" : "")}
              d={splinePath(points)}
              markerEnd="url(#pgPlanArrow)"
            />
          ))}
          {layout.edges.map(({ label }, i) =>
            label ? (
              <g key={i} className="pgPlanEdgeLabel">
                <rect
                  x={label.x - (label.text.length * LABEL_FONT * 0.6) / 2 - 3}
                  y={label.y - LABEL_FONT / 2 - 2}
                  width={label.text.length * LABEL_FONT * 0.6 + 6}
                  height={LABEL_FONT + 4}
                  rx={3}
                />
                <text x={label.x} y={label.y} fontSize={LABEL_FONT} textAnchor="middle" dominantBaseline="central">
                  {label.text}
                </text>
              </g>
            ) : null,
          )}
          {layout.nodes.map(({ node, x, y, width, height, lines, consumers }) => {
            const left = x - width / 2;
            const top = y - height / 2;
            const shared = consumers > 1;
            const isRoot = node.id === graph.root;
            return (
              <g
                key={node.id}
                className={
                  "pgPlanNode" +
                  (shared ? " shared" : "") +
                  (isRoot ? " root" : "") +
                  (selected === node.id ? " selected" : "")
                }
                tabIndex={0}
                role="button"
                aria-label={describe(node, consumers)}
                onClick={() => setSelected((s) => (s === node.id ? null : node.id))}
                onKeyDown={(e) => {
                  // Leave Ctrl/Cmd+Enter to the playground's run shortcut.
                  if ((e.key === "Enter" && !e.metaKey && !e.ctrlKey) || e.key === " ") {
                    e.preventDefault();
                    setSelected((s) => (s === node.id ? null : node.id));
                  } else if (e.key === "Escape") {
                    setSelected(null);
                  }
                }}
              >
                <title>{describe(node, consumers)}</title>
                <rect x={left} y={top} width={width} height={height} rx={5} />
                {lines.map((line, j) => (
                  <text
                    key={j}
                    className={j === 0 ? "kind" : j === lines.length - 1 ? "type" : "detail"}
                    x={left + PAD_X}
                    y={top + PAD_Y + LINE * j + LINE / 2}
                    fontSize={FONT}
                    dominantBaseline="central"
                  >
                    {line}
                  </text>
                ))}
                {shared ? (
                  <g className="pgPlanBadge">
                    <rect
                      x={left + width - PAD_X - badgeText(consumers).length * CHAR - 4}
                      y={top + PAD_Y + 1}
                      width={badgeText(consumers).length * CHAR + 8}
                      height={LINE - 2}
                      rx={7}
                    />
                    <text
                      x={left + width - PAD_X - (badgeText(consumers).length * CHAR) / 2}
                      y={top + PAD_Y + LINE / 2}
                      fontSize={FONT - 1}
                      textAnchor="middle"
                      dominantBaseline="central"
                    >
                      {badgeText(consumers)}
                    </text>
                  </g>
                ) : null}
              </g>
            );
          })}
        </svg>
      </div>
      {selectedNode ? <div className="pgPlanSelected">{describe(selectedNode, consumerCount(selectedNode.id))}</div> : null}
    </div>
  );
}
