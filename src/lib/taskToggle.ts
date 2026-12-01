// Ticking a task inside the editor: Ctrl+Enter on its line, or a click on its box (issue #34).
//
// The same edit the start page makes through core: the one character between the brackets flips and nothing else on
// the line moves, so the ID at its end and the bytes around it stay as they were.

const TASK = /^([ \t]*(?:[-*+]|\d{1,9}[.)]) +)\[( |x|X)\]/

/** Where the box of a task line is (`[` to `]` inclusive, as offsets in the line), and whether it is ticked. */
export function checkboxIn(line: string): { from: number; to: number; done: boolean } | null {
  const m = TASK.exec(line)
  if (!m) return null
  const from = m[1].length
  return { from, to: from + 3, done: m[2] !== ' ' }
}

/** The line with its box flipped, or null for a line that is not a task. */
export function toggledLine(line: string): string | null {
  const box = checkboxIn(line)
  if (!box) return null
  return line.slice(0, box.from + 1) + (box.done ? ' ' : 'x') + line.slice(box.from + 2)
}
