"use client";

import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";

import ResizeHandle from "@/components/ResizeHandle";
import { SchemaTree } from "@/components/SchemaPanel";
import { TypeWithAlignments, alignmentColour, renderTypeWithAlignments } from "@/components/TypeWithAlignments";
import type { PlanGraph as PlanGraphData, PlanGraphEdge, PlanGraphNode, SchemaDisplayNode, SpanInfo } from "@/lib/types";

// Sizes in SVG units; text is DM Mono at FONT px, so width follows the character count.
const FONT = 12;
const CHAR = FONT * 0.6;
const PAD_X = 10;
const NODE_H = 30;
const ID_D = 18;
const ID_GAP = 7;
const MAX_CHARS = 48;
const ROLE_FONT = 10.5;
const ROLE_CHAR = ROLE_FONT * 0.6;
// How far back from the arrowhead a role label sits along its edge, and how far beside it.
const ROLE_BACK = 16;
const ROLE_GAP = 4;
const CHIP = 17;
const CHIP_FONT = 11.5;
const RESULT_W = 72;
const RESULT_H = 26;
const RESULT_KEY = "result";
// Fitting never shrinks text below ~9px; the zoom-out button goes further.
const FIT_MIN_ZOOM = 0.75;
const MIN_ZOOM = 0.3;
const MAX_ZOOM = 2;

// Consumers whose input slots are not self-explanatory get their role on the edge.
const ROLE_KINDS = new Set(["projection", "lift", "filter", "group", "binary_expr"]);

interface Point {
  x: number;
  y: number;
}

interface LaidOutNode {
  node: PlanGraphNode;
  x: number;
  y: number;
  width: number;
  text: string;
}

interface LaidOutEdge {
  shape: boolean;
  points: Point[];
  /** Producer and consumer node ids; the consumer is null for the edge into the result. */
  from: number;
  to: number | null;
  /** Where the chips for the producer's cardinality go: dagre's label position. */
  alignments: { names: string[]; at: Point } | null;
  role: { text: string; at: Point; anchor: "start" | "end" } | null;
}

interface Layout {
  width: number;
  height: number;
  nodes: LaidOutNode[];
  result: Point;
  edges: LaidOutEdge[];
}

/** The alignments a lift zips with its donor: the first `zip_depth` of its own. */
function zipped(node: PlanGraphNode): string[] {
  return node.alignments.slice(0, node.zip_depth ?? 0);
}

/** The words after the kind: the node's detail, or `at` before a lift's zipped alignments. */
function nodeDetail(node: PlanGraphNode): string | undefined {
  return zipped(node).length > 0 ? "at" : node.detail;
}

/** The detail with any zipped alignments spelled out, for text and screen readers. */
function detailText(node: PlanGraphNode): string {
  const detail = nodeDetail(node);
  return detail === undefined ? "" : " " + [detail, ...zipped(node)].join(" ");
}

function nodeText(node: PlanGraphNode): string {
  const detail = nodeDetail(node);
  const text = detail !== undefined ? `${node.kind} ${detail}` : node.kind;
  return text.length > MAX_CHARS ? text.slice(0, MAX_CHARS - 1) + "…" : text;
}

/** Width of a node's zipped-alignment chips, with a space before them; 0 without any. */
function zippedWidth(node: PlanGraphNode): number {
  const count = zipped(node).length;
  return count > 0 ? CHAR + count * CHIP : 0;
}

/** A detail as shown in the panels below the graph: zipped alignments as chips. */
function Detail({ node }: { node: PlanGraphNode }) {
  const detail = nodeDetail(node);
  if (detail === undefined) return null;
  return (
    <>
      {" " + detail}
      {zipped(node).length > 0 ? (
        <>
          {" "}
          <span className="pgPlanZipped">
            {zipped(node).map((name, i) => (
              <span key={i} className={`pgPlanChip alignment${alignmentColour(name)}`}>
                {name}
              </span>
            ))}
          </span>
        </>
      ) : null}
    </>
  );
}

/** The point `distance` back from the end of a polyline. */
function pointBeforeEnd(points: Point[], distance: number): Point {
  let left = distance;
  for (let i = points.length - 1; i > 0; i--) {
    const a = points[i - 1];
    const b = points[i];
    const len = Math.hypot(b.x - a.x, b.y - a.y);
    if (len >= left) {
      const t = len === 0 ? 0 : left / len;
      return { x: b.x + (a.x - b.x) * t, y: b.y + (a.y - b.y) * t };
    }
    left -= len;
  }
  return points[0] ?? { x: 0, y: 0 };
}

/** Puts a role label beside its edge near the arrowhead, on the side the edge comes
 * from, so it covers neither the line nor the arrow and converging labels fan out. */
function placeRole(text: string, points: Point[]): NonNullable<LaidOutEdge["role"]> {
  const at = pointBeforeEnd(points, ROLE_BACK);
  const end = points[points.length - 1];
  const dx = end.x - at.x;
  const dy = end.y - at.y;
  if (Math.abs(dx) < 0.4 * Math.abs(dy)) {
    // Mostly vertical: label to the right of the line.
    return { text, at: { x: at.x + ROLE_GAP, y: at.y }, anchor: "start" };
  }
  // Slanted: label above the line, on the side it arrives from.
  return dx > 0
    ? { text, at: { x: at.x - ROLE_GAP, y: at.y - ROLE_FONT / 2 - 1 }, anchor: "end" }
    : { text, at: { x: at.x + ROLE_GAP, y: at.y - ROLE_FONT / 2 - 1 }, anchor: "start" };
}

async function computeLayout(graph: PlanGraphData): Promise<Layout> {
  const { default: dagre } = await import("@dagrejs/dagre");
  const g = new dagre.graphlib.Graph({ multigraph: true });
  g.setGraph({ rankdir: "TB", nodesep: 28, ranksep: 40, edgesep: 14, marginx: 14, marginy: 12 });
  g.setDefaultEdgeLabel(() => ({}));

  const byId = new Map(graph.nodes.map((n) => [n.id, n]));
  for (const node of graph.nodes) {
    const width = PAD_X + ID_D + ID_GAP + nodeText(node).length * CHAR + zippedWidth(node) + PAD_X;
    g.setNode(String(node.id), { width, height: NODE_H });
  }
  g.setNode(RESULT_KEY, { width: RESULT_W, height: RESULT_H });

  type Pending = {
    v: string;
    w: string;
    name: string;
    shape: boolean;
    producer: PlanGraphNode;
    alignments: string[];
    role: string | null;
  };
  const pending: Pending[] = graph.edges.map((edge: PlanGraphEdge, i) => {
    const consumer = byId.get(edge.target)!;
    const producer = byId.get(edge.source)!;
    return {
      v: String(edge.source),
      w: String(edge.target),
      name: String(i),
      shape: edge.shape === true,
      producer,
      alignments: producer.alignments,
      // Shape edges (a projection's input, a lift's donor) both only lend their shape.
      role: !ROLE_KINDS.has(consumer.kind) ? null : edge.shape ? "donor" : edge.role,
    };
  });
  pending.push({
    v: String(graph.root),
    w: RESULT_KEY,
    name: RESULT_KEY,
    shape: false,
    producer: byId.get(graph.root)!,
    alignments: byId.get(graph.root)!.alignments,
    role: null,
  });
  for (const e of pending) {
    // Reserve room mid-edge for the chips; role labels sit by the arrowhead.
    const label = e.alignments.length > 0 ? { width: e.alignments.length * CHIP + 4, height: CHIP + 2, labelpos: "c" as const } : {};
    g.setEdge(e.v, e.w, label, e.name);
  }

  dagre.layout(g);

  const nodes = graph.nodes.map((node) => {
    const n = g.node(String(node.id));
    return { node, x: n.x ?? 0, y: n.y ?? 0, width: n.width, text: nodeText(node) };
  });
  const r = g.node(RESULT_KEY);
  const edges = pending.map((p) => {
    const e = g.edge({ v: p.v, w: p.w, name: p.name });
    const points = e.points ?? [];
    return {
      shape: p.shape,
      points,
      from: p.producer.id,
      to: p.w === RESULT_KEY ? null : Number(p.w),
      alignments:
        p.alignments.length > 0 && e.x !== undefined && e.y !== undefined ? { names: p.alignments, at: { x: e.x, y: e.y } } : null,
      role: p.role && points.length > 1 ? placeRole(p.role, points) : null,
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

interface AlignmentFocus {
  name: string;
  /** Nodes whose output carries the alignment. */
  carriers: Set<number>;
  /** Carriers none of whose inputs carry it: where the alignment comes from. */
  origins: Set<number>;
  /** Nodes with an input that has it at the top level and an output that has it nowhere:
   * where it ends, folded by an aggregate or replaced by a filter's fresh alignment. A node
   * that only reads other fields of a struct holding the alignment does not end it. */
  folds: Set<number>;
}

/** Whether a traced alignment flows along the edge `from` -> `to` (null: into the result):
 * from a carrier into a carrier or into the node where it ends. */
function edgeOn(focus: AlignmentFocus | null, from: number, to: number | null, root: number): boolean {
  if (!focus || !focus.carriers.has(from)) return false;
  return to === null ? focus.carriers.has(root) : focus.carriers.has(to) || focus.folds.has(to);
}

/** Every alignment in a type, nested ones included: a struct whose field is a table carries the table's alignment. */
function typeAlignments(node: SchemaDisplayNode, into: Set<string> = new Set()): Set<string> {
  for (const name of node.alignments) into.add(name);
  for (const field of node.fields ?? []) typeAlignments(field, into);
  return into;
}

function alignmentFocus(graph: PlanGraphData, name: string): AlignmentFocus {
  const carriers = new Set(graph.nodes.filter((n) => typeAlignments(n.type_tree).has(name)).map((n) => n.id));
  const byId = new Map(graph.nodes.map((n) => [n.id, n]));
  const fedBy = new Set<number>();
  const folds = new Set<number>();
  for (const edge of graph.edges) {
    if (!carriers.has(edge.source)) continue;
    fedBy.add(edge.target);
    if (!carriers.has(edge.target) && byId.get(edge.source)!.alignments.includes(name)) folds.add(edge.target);
  }
  return {
    name,
    carriers,
    origins: new Set([...carriers].filter((id) => !fedBy.has(id))),
    folds,
  };
}

function nodeLabel(node: PlanGraphNode): string {
  return `${node.id} ${node.kind}${detailText(node)}`;
}

/** The trace strip as one sentence, for screen readers. */
function traceSummary(focus: AlignmentFocus, byId: Map<number, PlanGraphNode>): string {
  const names = (ids: Set<number>) => [...ids].map((id) => nodeLabel(byId.get(id)!)).join(", ");
  const ends = focus.folds.size > 0 ? `; ends at ${names(focus.folds)}` : "";
  return `Alignment ${focus.name} from ${names(focus.origins)}${ends}`;
}

/** Nodes named as in the graph: the id in its circle, then kind and detail. */
function NodeList({ ids, byId }: { ids: number[]; byId: Map<number, PlanGraphNode> }) {
  return ids.map((id, i) => {
    const node = byId.get(id)!;
    return (
      <span key={id}>
        {i > 0 ? ", " : null}
        <span className="pgPlanSelectedId">{node.id}</span> {node.kind}
        <Detail node={node} />
      </span>
    );
  });
}

/** A B-spline through dagre's control points (the same curve as d3's curveBasis). */
function splinePath(points: Point[]): string {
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

interface AlignmentChipsProps {
  /** Not built yet: hidden. */
  unbuilt?: boolean;
  names: string[];
  /** The tooltip; defaults to the cardinality the chips spell. */
  title?: string;
  at: Point;
  on: boolean;
  /** The alignment pinned by a tap, click or Enter, if any. */
  pinned: string | null;
  /** Indices of the chips that are tab stops (each alignment's first chip in the graph). */
  tabStops: Set<number>;
  onHover: (name: string | null) => void;
  onPin: (name: string) => void;
}

function AlignmentChips({ names, title, at, on, pinned, tabStops, onHover, onPin, unbuilt }: AlignmentChipsProps) {
  const left = at.x - (names.length * CHIP) / 2;
  const top = at.y - CHIP / 2;
  return (
    <g className={"pgPlanAlignmentChips" + (on ? " on" : "") + (unbuilt ? " unbuilt" : "")}>
      <title>{title ?? `@ (${names.join(", ")}${names.length === 1 ? "," : ""})`}</title>
      {names.map((name, i) => (
        <g
          key={i}
          className={`pgPlanAlignment alignment${alignmentColour(name)}`}
          tabIndex={tabStops.has(i) ? 0 : -1}
          role="button"
          aria-label={`Alignment ${name}`}
          aria-pressed={pinned === name}
          onPointerEnter={(e) => {
            if (e.pointerType === "mouse") onHover(name);
          }}
          onPointerLeave={(e) => {
            if (e.pointerType === "mouse") onHover(null);
          }}
          onClick={() => onPin(name)}
          onKeyDown={(e) => {
            if ((e.key === "Enter" && !e.metaKey && !e.ctrlKey) || e.key === " ") {
              e.preventDefault();
              onPin(name);
            }
          }}
        >
          <rect x={left + i * CHIP} y={top} width={CHIP} height={CHIP} />
          <text
            x={left + i * CHIP + CHIP / 2}
            y={at.y}
            fontSize={name.length > 1 ? CHIP_FONT - 2 : CHIP_FONT}
            textAnchor="middle"
            dominantBaseline="central"
          >
            {name}
          </text>
        </g>
      ))}
      <rect className="pgPlanAlignmentChipsOutline" x={left} y={top} width={names.length * CHIP} height={CHIP} />
    </g>
  );
}

interface PlanGraphProps {
  graph: PlanGraphData;
  /** Called with the query span of the node in focus (hovered, else selected), or null. */
  onHighlight?: (span: SpanInfo | null) => void;
  /** The graph's height as the reader set it; null for its own (capped) height. */
  height: number | null;
  onHeightChange: (height: number | null) => void;
  /** The nodes built so far, for a plan shown while it is built; the rest are
   * hidden in their final places. Undefined shows the whole plan. */
  built?: ReadonlySet<number>;
  /** The node the build is at, outlined; null for none. */
  current?: number | null;
}

/** The smallest height a reader can give the plan. */
export const PLAN_MIN_HEIGHT = 120;

export default function PlanGraph({ graph, onHighlight, height, onHeightChange, built, current = null }: PlanGraphProps) {
  const [layout, setLayout] = useState<Layout | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [zoom, setZoom] = useState(1);
  const [selected, setSelected] = useState<number | null>(null);
  const [hoverNode, setHoverNode] = useState<number | null>(null);
  // An alignment to trace: hovered with a mouse, or pinned by a tap or click.
  const [hoverAlignment, setHoverAlignment] = useState<string | null>(null);
  const [pinnedAlignment, setPinnedAlignment] = useState<string | null>(null);
  const scrollerRef = useRef<HTMLDivElement>(null);
  const scrollerId = useId();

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
    if (!scroller) return;
    // A plan shown while it is built follows the node being built instead.
    if (built !== undefined) return;
    const frame = requestAnimationFrame(() => {
      scroller.scrollTop = scroller.scrollHeight;
      scroller.scrollLeft = layout.result.x * z - scroller.clientWidth / 2;
    });
    return () => cancelAnimationFrame(frame);
  }, [layout]);

  // Bring the node being built into view when it is outside.
  useEffect(() => {
    const scroller = scrollerRef.current;
    const placed = layout?.nodes.find(({ node }) => node.id === current);
    if (!scroller || !placed) return;
    const x = placed.x * zoom;
    const y = placed.y * zoom;
    const margin = NODE_H * zoom;
    const outside =
      x < scroller.scrollLeft + margin ||
      x > scroller.scrollLeft + scroller.clientWidth - margin ||
      y < scroller.scrollTop + margin ||
      y > scroller.scrollTop + scroller.clientHeight - margin;
    if (!outside) return;
    const reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    scroller.scrollTo({
      left: x - scroller.clientWidth / 2,
      top: y - scroller.clientHeight / 2,
      behavior: reduce ? "auto" : "smooth",
    });
  }, [current, layout, zoom]);

  // The node in focus marks its source in the editor; leaving the graph clears it.
  const focusNode = hoverNode ?? selected;
  useEffect(() => {
    onHighlight?.(graph.nodes.find((n) => n.id === focusNode)?.span ?? null);
  }, [focusNode, graph, onHighlight]);
  useEffect(() => () => onHighlight?.(null), [onHighlight]);

  function toggle(id: number) {
    setSelected((s) => (s === id ? null : id));
  }

  if (error) return <div className="pgPlanGraphLoading">Could not lay out the plan: {error}</div>;
  if (!layout) return <div className="pgPlanGraphLoading">Laying out plan&hellip;</div>;

  const isBuilt = (id: number) => built === undefined || built.has(id);
  // A node is built after its producers, so an edge is built with its consumer;
  // the edge into the result, with the root.
  const edgeBuilt = (to: number | null) => isBuilt(to ?? graph.root);
  // What a trace or selection names is limited to the nodes built so far.
  const builtFocus = (f: AlignmentFocus): AlignmentFocus =>
    built === undefined
      ? f
      : {
          ...f,
          carriers: new Set([...f.carriers].filter(isBuilt)),
          origins: new Set([...f.origins].filter(isBuilt)),
          folds: new Set([...f.folds].filter(isBuilt)),
        };
  const selectedNode = selected !== null && isBuilt(selected) ? graph.nodes.find((n) => n.id === selected) : undefined;
  const activeAlignment = hoverAlignment ?? pinnedAlignment;
  // An alignment no built node carries yet has nothing to trace.
  const traced = (name: string | null): AlignmentFocus | null => {
    if (name === null) return null;
    const f = builtFocus(alignmentFocus(graph, name));
    return f.carriers.size > 0 ? f : null;
  };
  const focus = traced(activeAlignment);
  const pinnedFocus = traced(pinnedAlignment);
  const byId = new Map(graph.nodes.map((n) => [n.id, n]));
  const pinAlignment = (name: string) => setPinnedAlignment((p) => (p === name ? null : name));
  // One tab stop per alignment, on its first chip, so a large plan is not dozens of identical stops.
  const seenAlignments = new Set<string>();
  const chipTabStops = layout.edges.map(({ alignments, to }) => {
    const stops = new Set<number>();
    if (!edgeBuilt(to)) return stops;
    alignments?.names.forEach((name, i) => {
      if (!seenAlignments.has(name)) {
        seenAlignments.add(name);
        stops.add(i);
      }
    });
    return stops;
  });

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
      <div
        className="pgPlanScroller"
        id={scrollerId}
        ref={scrollerRef}
        style={height === null ? undefined : { height, maxHeight: "none" }}
        tabIndex={0}
        role="region"
        aria-label="Query plan graph"
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            setSelected(null);
            setPinnedAlignment(null);
          }
        }}
      >
        <svg
          className={"pgPlanSvg" + (focus ? ` focus alignment${alignmentColour(focus.name)}` : "")}
          width={layout.width * zoom}
          height={layout.height * zoom}
          viewBox={`0 0 ${layout.width} ${layout.height}`}
          onClick={(e) => {
            if (e.target === e.currentTarget) {
              setSelected(null);
              setPinnedAlignment(null);
            }
          }}
        >
          <defs>
            {/* Sized in user units, so a traced (thicker) edge keeps the same arrowhead. */}
            <marker
              id="pgPlanArrow"
              viewBox="0 0 8 8"
              refX="8"
              refY="4"
              markerUnits="userSpaceOnUse"
              markerWidth="8"
              markerHeight="8"
              orient="auto"
            >
              <path className="pgPlanArrow" d="M0,0L8,4L0,8z" />
            </marker>
          </defs>
          {layout.edges.map(({ shape, points, from, to }, i) => (
            <path
              key={i}
              className={
                "pgPlanEdge" +
                (shape ? " shape" : "") +
                (edgeOn(focus, from, to, graph.root) ? " on" : "") +
                (edgeBuilt(to) ? "" : " unbuilt")
              }
              d={splinePath(points)}
              markerEnd="url(#pgPlanArrow)"
            />
          ))}
          {layout.edges.map(({ role, from, to }, i) =>
            role ? (
              <g
                key={i}
                className={
                  "pgPlanRole" + (edgeOn(focus, from, to, graph.root) ? " on" : "") + (edgeBuilt(to) ? "" : " unbuilt")
                }
              >
                <rect
                  x={role.anchor === "start" ? role.at.x - 1 : role.at.x - role.text.length * ROLE_CHAR - 1}
                  y={role.at.y - ROLE_FONT / 2 - 1}
                  width={role.text.length * ROLE_CHAR + 2}
                  height={ROLE_FONT + 2}
                  rx={2}
                />
                <text x={role.at.x} y={role.at.y} fontSize={ROLE_FONT} textAnchor={role.anchor} dominantBaseline="central">
                  {role.text}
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
                  `pgPlanNode kind-${node.kind}` +
                  (selected === node.id ? " selected" : "") +
                  (focus?.carriers.has(node.id) ? " on" : "") +
                  (focus?.origins.has(node.id) ? " origin" : "") +
                  (focus?.folds.has(node.id) ? " fold" : "") +
                  (isBuilt(node.id) ? "" : " unbuilt") +
                  (current === node.id ? " current" : "")
                }
                tabIndex={0}
                role="button"
                aria-label={`${node.id}: ${node.kind}${detailText(node)}`}
                aria-pressed={selected === node.id}
                onClick={() => toggle(node.id)}
                onPointerEnter={(e) => {
                  if (e.pointerType === "mouse") setHoverNode(node.id);
                }}
                onPointerLeave={(e) => {
                  if (e.pointerType === "mouse") setHoverNode(null);
                }}
                onKeyDown={(e) => {
                  // Leave Ctrl/Cmd+Enter to the playground's run shortcut.
                  if ((e.key === "Enter" && !e.metaKey && !e.ctrlKey) || e.key === " ") {
                    e.preventDefault();
                    toggle(node.id);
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
                  {/* A lift's `at` reads with its kind; the zipped alignments follow as chips. */}
                  <tspan className="pgPlanKind">{zipped(node).length > 0 ? text : node.kind}</tspan>
                  {zipped(node).length === 0 && text.length > node.kind.length ? (
                    <tspan className="pgPlanDetail">{text.slice(node.kind.length)}</tspan>
                  ) : null}
                </text>
              </g>
            );
          })}
          {/* Chips after the nodes, so tabbing reaches the nodes first. */}
          {layout.edges.map(({ alignments, from, to }, i) =>
            alignments ? (
              <AlignmentChips
                key={i}
                names={alignments.names}
                at={alignments.at}
                on={edgeOn(focus, from, to, graph.root)}
                pinned={pinnedAlignment}
                tabStops={chipTabStops[i]}
                onHover={setHoverAlignment}
                onPin={pinAlignment}
                unbuilt={!edgeBuilt(to)}
              />
            ) : null,
          )}
          {/* A lift's zipped alignments, in the node after its `at`; traced like edge chips. */}
          {layout.nodes.map(({ node, x, y, width, text }) => {
            const names = zipped(node);
            if (names.length === 0) return null;
            // One space after the label text, then the chips.
            const chipsLeft = x - width / 2 + PAD_X + ID_D + ID_GAP + (text.length + 1) * CHAR;
            return (
              <AlignmentChips
                key={`zipped-${node.id}`}
                names={names}
                title={`Zipped with the donor: ${names.join(", ")}`}
                at={{ x: chipsLeft + (names.length * CHIP) / 2, y }}
                on={focus?.carriers.has(node.id) ?? false}
                pinned={pinnedAlignment}
                tabStops={new Set()}
                unbuilt={!isBuilt(node.id)}
                onHover={(name) => {
                  // The chips sit on the node: keep it hovered while the pointer is over them.
                  setHoverAlignment(name);
                  setHoverNode(name === null ? null : node.id);
                }}
                onPin={pinAlignment}
              />
            );
          })}
          <g
            className={
              "pgPlanResult" + (focus?.carriers.has(graph.root) ? " on" : "") + (isBuilt(graph.root) ? "" : " unbuilt")
            }
          >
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
      <ResizeHandle
        target={scrollerRef}
        targetId={scrollerId}
        label="Resize query plan"
        height={height}
        min={PLAN_MIN_HEIGHT}
        onResize={onHeightChange}
        onReset={() => onHeightChange(null)}
      />
      {/* Always mounted, so screen readers announce changes; pins only, not hovers. */}
      <div className="pgSrOnly" aria-live="polite">
        {pinnedFocus ? traceSummary(pinnedFocus, byId) : ""}
      </div>
      {focus ? (
        <div className="pgPlanSelected">
          <span className={`pgPlanAlignmentName alignment${alignmentColour(focus.name)}`}>{focus.name}</span>
          {" from "}
          <NodeList ids={[...focus.origins]} byId={byId} />
          {focus.folds.size > 0 ? (
            <>
              {"; ends at "}
              <NodeList ids={[...focus.folds]} byId={byId} />
            </>
          ) : null}
        </div>
      ) : null}
      {selectedNode ? (
        <div className="pgPlanSelected pgPlanDetails">
          <div className="pgPlanDetailsHead">
            <span>
              <span className="pgPlanSelectedId">{selectedNode.id}</span> {selectedNode.kind}
              <Detail node={selectedNode} />
            </span>
            <TypeWithAlignments node={selectedNode.type_tree} />
          </div>
          {selectedNode.type_tree.fields ? (
            <SchemaTree nodes={selectedNode.type_tree.fields} renderType={renderTypeWithAlignments} />
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
