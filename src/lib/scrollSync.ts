// Keeping the two halves of the split view on the same part of the note.
//
// The rendered note has one anchor per top-level block (`data-line` from core's renderer, measured as an offset from
// the top of the preview), and the editor knows the line at any height. Between two anchors the position is
// interpolated, so a long paragraph scrolls smoothly instead of jumping from block to block.

export interface Anchor {
  /** 1-based source line the block starts on. */
  line: number
  /** The block's top, in pixels from the top of the scrolled content. */
  top: number
}

/** Anchors in document order with both coordinates increasing; out-of-order ones (a block moved by CSS) are dropped. */
export function monotonic(anchors: Anchor[]): Anchor[] {
  const out: Anchor[] = []
  for (const a of [...anchors].sort((x, y) => x.line - y.line)) {
    const last = out[out.length - 1]
    if (!last || (a.line > last.line && a.top >= last.top)) out.push(a)
  }
  return out
}

function between(anchors: Anchor[], value: number, key: 'line' | 'top'): [Anchor, Anchor] | null {
  for (let i = 0; i + 1 < anchors.length; i++) {
    if (value >= anchors[i][key] && value < anchors[i + 1][key]) return [anchors[i], anchors[i + 1]]
  }
  return null
}

/** Where in the preview a (fractional) source line is. */
export function topForLine(anchors: Anchor[], line: number): number {
  const list = monotonic(anchors)
  if (list.length === 0) return 0
  if (line <= list[0].line) return list[0].top * Math.max(0, line - 1) / Math.max(1, list[0].line - 1)
  const pair = between(list, line, 'line')
  if (!pair) return list[list.length - 1].top
  const [a, b] = pair
  return a.top + ((line - a.line) / (b.line - a.line)) * (b.top - a.top)
}

/** Which (fractional) source line sits at a height in the preview. */
export function lineForTop(anchors: Anchor[], top: number): number {
  const list = monotonic(anchors)
  if (list.length === 0) return 1
  if (top <= list[0].top) return list[0].top <= 0 ? list[0].line : 1 + (top / list[0].top) * (list[0].line - 1)
  const pair = between(list, top, 'top')
  if (!pair) return list[list.length - 1].line
  const [a, b] = pair
  if (b.top === a.top) return a.line
  return a.line + ((top - a.top) / (b.top - a.top)) * (b.line - a.line)
}
