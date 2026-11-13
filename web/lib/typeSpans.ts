/** A source range in code points (Python string offsets), end exclusive. */
interface Span {
  start: number;
  end: number;
}

/** The innermost span containing the character at code point `index`, and
 * the stretch around `index` where that span stays innermost (its own text
 * between its children). Spans nest or are disjoint; ties in length go to the
 * later span, the deeper node in the pre-order list the compiler returns. */
export function typeAt<T extends Span>(
  spans: readonly T[],
  index: number,
): { node: T; from: number; to: number } | null {
  let node: T | null = null;
  for (const span of spans) {
    if (span.start <= index && index < span.end) {
      if (!node || span.end - span.start <= node.end - node.start) node = span;
    }
  }
  if (!node) return null;
  let from = node.start;
  let to = node.end;
  for (const span of spans) {
    if (span === node || span.start < node.start || span.end > node.end) continue;
    if (span.end <= index) from = Math.max(from, span.end);
    else if (span.start > index) to = Math.min(to, span.start);
  }
  return { node, from, to };
}

/** The number of code points before UTF-16 position `pos` of `text`. */
export function utf16ToCodePoint(text: string, pos: number): number {
  let points = 0;
  for (let i = 0; i < pos; i++) {
    // The low half of a surrogate pair belongs to the code point before it.
    if (!(isLowSurrogate(text.charCodeAt(i)) && i > 0 && isHighSurrogate(text.charCodeAt(i - 1)))) points++;
  }
  return points;
}

function isHighSurrogate(unit: number): boolean {
  return unit >= 0xd800 && unit <= 0xdbff;
}

function isLowSurrogate(unit: number): boolean {
  return unit >= 0xdc00 && unit <= 0xdfff;
}
