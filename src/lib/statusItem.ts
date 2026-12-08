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
  /** What the folder needs from the person, in a few words (`needFor`), or null. */
  needs: string | null
}

export function statusItem(facts: ItemFacts): { text: string; tone: ItemTone } {
  if (facts.npMissing) return { text: 'np not found', tone: 'warn' }
  if (!facts.vaultOpen) return { text: 'No folder open', tone: 'off' }
  // np's own words while it works ("embedding 3/12 chunks"): they already carry the count, and they are what the log says.
  if (facts.status?.tone === 'busy') return { text: facts.status.text, tone: 'busy' }
  if (facts.needs) return { text: facts.needs, tone: 'warn' }
  if (facts.status?.tone === 'warn') return { text: facts.status.text, tone: 'warn' }
  if (facts.awaitingIndex > 0) {
    return { text: facts.awaitingIndex === 1 ? '1 note not indexed' : `${facts.awaitingIndex} notes not indexed`, tone: 'warn' }
  }
  return { text: 'Up to date', tone: 'ok' }
}

/** Something only the person can do before this folder is searched by meaning, and the button that does it. */
export interface Need {
  /** The few words at the foot of the sidebar. */
  word: string
  /** The sentence in the status popover. */
  sentence: string
  action: 'allowServer' | 'useServer' | 'models' | 'endpoints'
  button: string
}

export interface NeedFacts {
  /** The queue held this folder's vectors for the embedding server's host (`needsServerConsent`); `host` is null when
   *  np names a server Jott has none set up for. */
  serverAsk: { host: string | null } | null
  /** An embedding server is saved in Settings → Endpoints. */
  serverReady: boolean
  /** Its host, so the sentence beside the button says where note text would go. */
  serverHost?: string | null
  /** note-processor takes its vectors from that server. */
  serverInUse: boolean
  /** The queue asked about the local model download (`needsConsent`). */
  modelAsked: boolean
  /** The consent card is up because np has no embedding engine to use. */
  cardShown: boolean
}

/** Decides what, if anything, the folder needs. It used to be one phrase — "Needs your answer" — for four different
 *  questions, one of them already answered by a server the person had set up. */
export function needFor(facts: NeedFacts): Need | null {
  if (facts.serverAsk) {
    return facts.serverAsk.host === null
      ? {
          word: 'Set up the embedding server',
          sentence: 'note-processor is set to take its vectors from a server, and none is set up in Jott, so this folder is searched by words only.',
          action: 'endpoints',
          button: 'Open Endpoints',
        }
      : {
          word: 'Allow the embedding server',
          sentence: `This folder has not been allowed to send its notes to ${facts.serverAsk.host} yet, so it is searched by words only.`,
          action: 'allowServer',
          button: 'Allow for this folder',
        }
  }
  if (facts.serverInUse) return null
  if (facts.serverReady && (facts.cardShown || facts.modelAsked)) {
    return {
      word: 'Embedding server not in use',
      sentence: `An embedding server${facts.serverHost ? ` at ${facts.serverHost}` : ''} is set up but not in use, so this folder is searched by words only. Using it sends the text of this folder’s notes there.`,
      action: 'useServer',
      button: 'Use it for this folder',
    }
  }
  if (facts.cardShown || facts.modelAsked) {
    return {
      word: 'Meaning search off',
      sentence: 'No embedding model is set up, so this folder is searched by words only. Download one in Local models, or use a server from Endpoints.',
      action: 'models',
      button: 'Open Local models',
    }
  }
  return null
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
