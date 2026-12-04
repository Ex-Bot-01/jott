/**
 * The corner's rules. A toast that asks something stays until it is answered; one that only tells something goes by
 * itself after `INFO_MS`, and what it said can still be read in the status popover.
 */

export type ToastKind =
  | 'download'
  | 'rerank-download'
  | 'consent'
  | 'model-ready'
  | 'models-intro'
  | 'history-hint'
  | 'notice'
  | 'problem'
  | 'warning'

/** Toasts that wait for a person: a question, or something still in progress. */
const STAYS: ReadonlySet<ToastKind> = new Set(['download', 'rerank-download', 'consent', 'models-intro', 'history-hint', 'problem'])

export const INFO_MS = 8000

export function staysUntilAnswered(kind: ToastKind): boolean {
  return STAYS.has(kind)
}

/** How long a toast of this kind stays before it goes by itself; `null` means it does not. */
export function lifetime(kind: ToastKind): number | null {
  return staysUntilAnswered(kind) ? null : INFO_MS
}
