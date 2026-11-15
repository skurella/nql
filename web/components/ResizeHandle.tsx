"use client";

import { useRef, type RefObject } from "react";

interface Props {
  /** The element whose height the handle sets; measured when a drag starts. */
  target: RefObject<HTMLElement | null>;
  targetId: string;
  label: string;
  /** The current height; null while the element sizes itself. */
  height: number | null;
  min: number;
  onResize: (height: number) => void;
  /** On double-click: back to the element's own height. */
  onReset: () => void;
}

/** The largest height, as a share of the window's. */
const MAX_SHARE = 0.85;
const KEY_STEP = 16;

/** A bar under a pane that drags, or steps with the arrow keys, its height. */
export default function ResizeHandle({ target, targetId, label, height, min, onResize, onReset }: Props) {
  const drag = useRef<{ startY: number; startHeight: number } | null>(null);
  const max = () => Math.max(min, Math.round(window.innerHeight * MAX_SHARE));
  // Whole pixels, so the pane's content stays on the pixel grid.
  const clamp = (h: number) => Math.round(Math.min(Math.max(h, min), max()));
  const current = () => height ?? target.current?.getBoundingClientRect().height ?? min;
  const end = () => {
    drag.current = null;
  };

  return (
    <div
      className="pgResizeHandle"
      role="separator"
      aria-orientation="horizontal"
      aria-label={label}
      aria-controls={targetId}
      aria-valuemin={min}
      aria-valuenow={Math.round(current())}
      tabIndex={0}
      title="Drag to resize; double-click to reset"
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        // Keeps the drag from selecting text.
        e.preventDefault();
        e.currentTarget.setPointerCapture(e.pointerId);
        drag.current = { startY: e.clientY, startHeight: current() };
      }}
      onPointerMove={(e) => {
        if (drag.current) onResize(clamp(drag.current.startHeight + e.clientY - drag.current.startY));
      }}
      onPointerUp={end}
      onLostPointerCapture={end}
      onDoubleClick={onReset}
      onKeyDown={(e) => {
        const step = e.key === "ArrowDown" ? KEY_STEP : e.key === "ArrowUp" ? -KEY_STEP : 0;
        if (step === 0) return;
        e.preventDefault();
        onResize(clamp(current() + step));
      }}
    />
  );
}
