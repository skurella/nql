"use client";

import { useEffect, useRef, useState, type RefObject } from "react";

interface Props {
  /** The element whose height the handle sets. */
  target: RefObject<HTMLElement | null>;
  targetId: string;
  label: string;
  /** The height the reader set; null while the element sizes itself. */
  height: number | null;
  min: number;
  onResize: (height: number) => void;
  /** On double-click or Enter: back to the element's own height. */
  onReset: () => void;
}

/** The largest height, as a share of the window's. */
const MAX_SHARE = 0.85;
const KEY_STEP = 16;

/** A bar under a pane that drags, or steps with the arrow keys, its height. */
export default function ResizeHandle({ target, targetId, label, height, min, onResize, onReset }: Props) {
  const drag = useRef<{ startY: number; startHeight: number } | null>(null);
  // The element's rendered height and the largest allowed, for the drag's start and for assistive tech.
  const [measured, setMeasured] = useState(height ?? min);
  // Null until measured, so a height the reader set is not clamped to `min` on mount.
  const [measuredMax, setMeasuredMax] = useState<number | null>(null);
  const max = measuredMax ?? min;
  useEffect(() => {
    const element = target.current;
    if (!element) return;
    const measure = () => {
      setMeasured(Math.round(element.getBoundingClientRect().height));
      setMeasuredMax(Math.max(min, Math.round(window.innerHeight * MAX_SHARE)));
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    window.addEventListener("resize", measure);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", measure);
    };
  }, [target, min]);
  // A smaller window lowers the maximum; the height the reader set follows it down.
  useEffect(() => {
    if (measuredMax !== null && height !== null && height > measuredMax) onResize(measuredMax);
  }, [height, measuredMax, onResize]);
  // Whole pixels, so the pane's content stays on the pixel grid.
  const clamp = (h: number) => Math.round(Math.min(Math.max(h, min), max));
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
      aria-valuemax={max}
      aria-valuenow={clamp(measured)}
      tabIndex={0}
      title="Drag to resize; double-click to reset"
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        // Keeps the drag from selecting text.
        e.preventDefault();
        e.currentTarget.setPointerCapture(e.pointerId);
        drag.current = { startY: e.clientY, startHeight: clamp(measured) };
      }}
      onPointerMove={(e) => {
        if (drag.current) onResize(clamp(drag.current.startHeight + e.clientY - drag.current.startY));
      }}
      onPointerUp={end}
      onLostPointerCapture={end}
      onDoubleClick={onReset}
      onKeyDown={(e) => {
        // Mod-Enter is left to run the query.
        if (e.key === "Enter" && !e.metaKey && !e.ctrlKey) {
          e.preventDefault();
          onReset();
          return;
        }
        const step = e.key === "ArrowDown" ? KEY_STEP : e.key === "ArrowUp" ? -KEY_STEP : 0;
        if (step === 0) return;
        e.preventDefault();
        onResize(clamp(measured + step));
      }}
    />
  );
}
