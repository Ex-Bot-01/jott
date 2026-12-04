// What Settings → Models says about the two models note-processor can use, and which button each row offers.
//
// Both models are downloaded only from here, by a button press: opening a folder or switching reranking on fetches
// nothing. The sentences live in this file so each state has one wording a test can hold to account.

import type { EmbeddingModelStatus, RerankerStatus } from './ipc'

const MB = 1024 * 1024

export function sizeWords(bytes: number | null | undefined): string | null {
  if (bytes === null || bytes === undefined || bytes <= 0) return null
  return bytes >= 1024 * MB ? `${(bytes / (1024 * MB)).toFixed(1)} GB` : `${Math.round(bytes / MB)} MB`
}

export type ModelAction = 'download' | 'cancel' | 'retry' | null

export interface ModelRow {
  which: 'embedding' | 'reranker'
  title: string
  /** Why somebody would want it: highly recommended, or optional. */
  role: string
  /** Where it stands, in one sentence. */
  state: string
  /** Drawn as a bar only from bytes somebody counted. */
  progress: { done: number; total: number | null } | null
  action: ModelAction
  ready: boolean
}

export function embeddingRow(status: EmbeddingModelStatus | null): ModelRow {
  const base = {
    which: 'embedding' as const,
    title: 'Embedding model',
    role: 'Highly recommended. Lets search find notes by what they mean, not only by the words they contain.',
  }
  if (status === null) return { ...base, state: 'Asking note-processor…', progress: null, action: null, ready: false }
  if (status.external) {
    return { ...base, state: 'note-processor uses an embedding server, so there is nothing to download.', progress: null, action: null, ready: true }
  }
  const size = sizeWords(status.downloading?.bytesTotal ?? status.bytesTotal)
  if (status.busy === 'fetching' || status.downloading !== null) {
    const done = status.downloading?.bytesDone ?? null
    const total = status.downloading?.bytesTotal ?? status.bytesTotal
    const counted = done === null ? '' : total ? ` · ${sizeWords(done) ?? '0 MB'} of ${sizeWords(total)}` : ` · ${sizeWords(done) ?? '0 MB'}`
    return {
      ...base,
      state: `Downloading ${status.modelId}${counted}`,
      progress: done === null ? null : { done, total: total ?? null },
      action: status.busy === 'fetching' ? 'cancel' : null,
      ready: false,
    }
  }
  if (status.present === true) {
    return {
      ...base,
      state: status.enabled ? `${status.modelId} is downloaded and in use.` : `${status.modelId} is downloaded. Switching embeddings on…`,
      progress: null,
      action: null,
      ready: status.enabled,
    }
  }
  if (status.error !== null) {
    return { ...base, state: `The download failed: ${status.error}`, progress: null, action: 'retry', ready: false }
  }
  if (status.present === false) {
    return { ...base, state: `Not downloaded${size ? ` (${size})` : ''}. Search finds words only until it is.`, progress: null, action: 'download', ready: false }
  }
  return { ...base, state: 'Jott could not ask note-processor about the embedding model this time.', progress: null, action: 'retry', ready: false }
}

export function rerankerRow(status: RerankerStatus | null, installing: boolean): ModelRow {
  const base = {
    which: 'reranker' as const,
    title: 'Ranking model',
    role: 'Optional. Reorders the best search results so the closest match comes first. Slower on a computer without a graphics card.',
  }
  if (status === null) return { ...base, state: 'Asking note-processor…', progress: null, action: null, ready: false }
  if (!status.supported) {
    return { ...base, state: `This note-processor (${status.npVersion}) cannot rerank; it needs 0.7.0 or newer.`, progress: null, action: null, ready: false }
  }
  if (installing || status.busy === 'installing') {
    return { ...base, state: 'Installing the file you chose; note-processor is checking it…', progress: null, action: null, ready: false }
  }
  if (status.busy === 'fetching' || status.downloading !== null) {
    const done = status.downloading?.bytesDone ?? null
    const total = status.downloading?.bytesTotal ?? status.manual.bytes
    const counted = done === null ? '' : ` · ${sizeWords(done) ?? '0 MB'} of ${sizeWords(total)}`
    return {
      ...base,
      state: `Downloading ${status.modelId}${counted}`,
      progress: done === null ? null : { done, total },
      action: status.busy === 'fetching' ? 'cancel' : null,
      ready: false,
    }
  }
  if (status.present === true) return { ...base, state: `${status.modelId} is downloaded.`, progress: null, action: null, ready: true }
  if (status.error !== null) {
    return {
      ...base,
      state:
        `The download failed: ${status.error}. On a network that inspects encrypted traffic (common at work), ` +
        'note-processor cannot fetch it itself; your browser can, and the steps are below.',
      progress: null,
      action: 'retry',
      ready: false,
    }
  }
  if (status.present === false) {
    return { ...base, state: `Not downloaded (${sizeWords(status.manual.bytes)}).`, progress: null, action: 'download', ready: false }
  }
  return { ...base, state: 'Jott could not ask note-processor about the ranking model this time.', progress: null, action: 'retry', ready: false }
}

/** Whether either row is moving, so the window keeps asking. */
export function downloading(embedding: EmbeddingModelStatus | null, reranker: RerankerStatus | null): boolean {
  return (
    embedding?.busy === 'fetching' ||
    (embedding?.downloading ?? null) !== null ||
    reranker?.busy === 'fetching' ||
    reranker?.busy === 'installing' ||
    (reranker?.downloading ?? null) !== null
  )
}

/** A finished embedding download that still needs embeddings switched on: the button press was the consent. */
export function needsSwitchingOn(status: EmbeddingModelStatus | null): boolean {
  return status !== null && !status.external && status.present === true && !status.enabled && status.busy === null
}

export const MODELS_INTRO_KEY = 'jott.modelsIntroSeen'

/** The first-start card: shown once per installation, and never to somebody who already has embeddings. */
export function showModelsIntro(seen: boolean, status: EmbeddingModelStatus | null): boolean {
  if (seen || status === null) return false
  return !status.enabled && !status.external && status.present !== true && status.busy === null && status.downloading === null
}
