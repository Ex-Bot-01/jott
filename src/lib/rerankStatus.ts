// What the Settings panel says about note-processor's ranking model (np 0.7.0), from `RerankerStatus`.
//
// Kept out of the markup so each state has one sentence a test can hold to account — in particular the failure, which
// has to carry np's own words *and* say what a person can do about it, because the most likely cause measured so far
// is a network that inspects TLS: np's downloader refuses the proxy's certificate while a browser on the same machine
// gets the file in seconds.

import type { RerankerStatus } from './ipc'

const MB = 1024 * 1024

function mb(bytes: number): string {
  return `${Math.round(bytes / MB)} MB`
}

/** The strip across the note pane while the ranking model downloads (issue #34): until now that was said only inside
 *  Settings, so a 606 MB fetch ran with nothing on the main screen. `done`/`total` are np's numbers or null — a bar is
 *  drawn only from figures somebody measured. Null when nothing is downloading. */
export function rerankDownload(status: RerankerStatus | null): { line: string; done: number | null; total: number | null } | null {
  if (status === null || (status.busy !== 'fetching' && status.downloading === null)) return null
  const done = status.downloading?.bytesDone ?? null
  const total = status.downloading?.bytesTotal ?? status.manual.bytes ?? null
  const progress = done === null ? '' : total === null ? ` · ${mb(done)}` : ` · ${mb(done)} of ${mb(total)}`
  return { line: `downloading the ranking model${progress}`, done, total }
}

/** One line about where the ranking model stands, and whether the by-hand steps should be on screen. */
export function rerankerSummary(
  status: RerankerStatus | null,
  rerankOn: boolean,
  installing: boolean,
): { line: string; manual: boolean; retry: boolean } {
  if (status === null) return { line: 'Asking note-processor about the ranking model…', manual: false, retry: false }
  if (!status.supported) {
    return {
      line: `This note-processor (${status.npVersion}) has no ranking model — reranking needs 0.7.0 or newer. Search works as before.`,
      manual: false,
      retry: false,
    }
  }
  if (installing || status.busy === 'installing') {
    return { line: 'Installing the file you chose — note-processor is checking it against its pinned digest…', manual: false, retry: false }
  }
  if (status.busy === 'fetching' || status.downloading !== null) {
    const done = status.downloading?.bytesDone ?? null
    const total = status.downloading?.bytesTotal ?? status.manual.bytes
    const progress = done === null ? '' : ` ${mb(done)} of ${mb(total)}`
    return { line: `Downloading the ranking model…${progress}`, manual: false, retry: false }
  }
  if (status.present === true) return { line: 'Ranking model ready.', manual: false, retry: false }
  if (status.error !== null) {
    return {
      // np's words first. Then Jott's: the cause measured so far is a network that inspects encrypted traffic, which
      // np reports as "could not resolve the configured host" — wording that sends people to check their DNS.
      line:
        `note-processor could not download the ranking model: ${status.error}. ` +
        'On a network that inspects encrypted traffic (common at work), note-processor cannot fetch it itself — your browser can.',
      manual: true,
      retry: true,
    }
  }
  if (status.present === false) {
    // Nothing is fetched by switching reranking on: the download is a button in Models, pressed by the person.
    return rerankOn
      ? { line: `The ranking model is not downloaded (${mb(status.manual.bytes)}), so results keep their order. Download it in Models.`, manual: false, retry: true }
      : { line: `Not downloaded (${mb(status.manual.bytes)}). Download it in Models if you want reranking.`, manual: false, retry: false }
  }
  return { line: 'Jott could not ask note-processor about the ranking model this time.', manual: false, retry: true }
}

/** The by-hand steps, numbered by the panel. Only np's pinned values: the file, its size, and the digest np checks. */
export function manualSteps(status: RerankerStatus): string[] {
  return [
    `Download ${status.manual.fileName} (${mb(status.manual.bytes)}) with your browser from the address below.`,
    'Choose the downloaded file here. note-processor copies it into this folder’s index and refuses it unless it is exactly the pinned file.',
  ]
}

/** The Advanced number field: what to show, and whether a typed value is one np will accept (1–64, never clamped). */
export function topNValue(status: RerankerStatus | null): number {
  return status?.topN ?? status?.topNDefault ?? 5
}

export function topNAccepted(n: number): boolean {
  return Number.isInteger(n) && n >= 1 && n <= 64
}
