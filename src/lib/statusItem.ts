/**
 * The few words beside the dot at the foot of the sidebar. Everything longer lives in the popover it opens; this is
 * the one line that has to be true at a glance.
 */

import type { Status } from './statusLine'

export type ItemTone = 'ok' | 'busy' | 'warn' | 'off'

export interface ItemFacts {
  vaultOpen: boolean
  npMissing: boolean
  /** The last thing an ingest event said, from `statusFor`. */
  status: Status | null
  awaitingIndex: number
  /** An answer np is waiting for (the consent question, a settings gap). */
  needsAnswer: boolean
}

export function statusItem(facts: ItemFacts): { text: string; tone: ItemTone } {
  if (facts.npMissing) return { text: 'np not found', tone: 'warn' }
  if (!facts.vaultOpen) return { text: 'No folder open', tone: 'off' }
  if (facts.status?.tone === 'busy') {
    const progress = facts.status.progress
    if (progress && progress.total !== null && progress.total > 0) {
      return { text: `Indexing ${Math.min(100, Math.round((progress.done / progress.total) * 100))} %`, tone: 'busy' }
    }
    return { text: 'Indexing…', tone: 'busy' }
  }
  if (facts.needsAnswer) return { text: 'Needs your answer', tone: 'warn' }
  if (facts.status?.tone === 'warn') return { text: 'Index behind', tone: 'warn' }
  if (facts.awaitingIndex > 0) {
    return { text: facts.awaitingIndex === 1 ? '1 note not indexed' : `${facts.awaitingIndex} notes not indexed`, tone: 'warn' }
  }
  return { text: 'Up to date', tone: 'ok' }
}

/** The save state as one word for the top bar. */
export function saveWord(phase: 'clean' | 'dirty' | 'saving' | 'saved' | 'conflict'): string {
  switch (phase) {
    case 'saving':
      return 'Saving…'
    case 'dirty':
      return 'Unsaved'
    case 'conflict':
      return 'Changed on disk'
    case 'saved':
      return 'Saved'
    case 'clean':
      return ''
  }
}
