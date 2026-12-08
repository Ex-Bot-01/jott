// The sentences around the embedding server: what the consent card asks, what the Settings row says about it, and
// the warning before a change that makes note-processor embed everything again. Core decides; this only words it.

import { placeWords } from './chat'
import type { EmbedServerSettings, EmbedServerView, Place } from './ipc'

/** The question before the first note from a folder goes to the server. `host: null` means np's settings name a
 *  server and Jott has none set up, which is a different thing to ask for. */
export function serverConsentSentence(folder: string, host: string | null, place: Place | null): string {
  if (host === null || place === null) {
    return `note-processor is set to take its vectors from an embedding server, and none is set up in Jott. Set one up in Settings → Endpoints. Until then, notes in ${folder} are searched by their words only.`
  }
  return `Embedding sends the text of notes from ${folder} to ${host} (${placeWords(place)}), which computes their vectors. Allow it for this folder? Until then, it is searched by words only.`
}

/** One line under the row's title: where the vectors come from for the open folder. */
export function serverStateLine(view: EmbedServerView | null): string {
  if (view === null) return 'Reading…'
  if (!view.npSupports && !view.inUse) return 'Needs note-processor 0.10.0 or newer.'
  if (!view.ready) return 'Set the address, the model and the width to use a server.'
  if (!view.inUse) return 'Not in use. Notes are embedded on this computer.'
  if (view.allowedHere) return `In use. Notes from this folder are embedded by ${view.host}.`
  return 'In use, but this folder has not been allowed yet, so it is searched by words only.'
}

/** Said before saving, when the save would make note-processor embed every note again. */
export function reembedWarning(saved: EmbedServerSettings, form: EmbedServerSettings, inUse: boolean): string | null {
  if (!inUse) return null
  const moved =
    saved.model.trim() !== form.model.trim() ||
    saved.dim !== form.dim ||
    saved.prefixDoc !== form.prefixDoc ||
    saved.prefixQuery !== form.prefixQuery
  return moved ? 'Saving a new model, width or prefix makes note-processor embed every note again with the server.' : null
}
