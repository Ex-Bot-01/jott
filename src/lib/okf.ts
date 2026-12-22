// The rules around converting a note to the Open Knowledge Format, kept out of the dialog so they can be tested: what
// the person is told before the note leaves, when a converted note looks like it lost something, and where a copy goes.

import { placeWords } from './chat'
import type { Place } from './ipc'
import { linkGoal, normalise, type LinkGoal } from './noteLinks'

/** Where the reviewer id the person typed is remembered. Jott never guesses it from the computer: OKF's `okf-generate`
 *  skill forbids inferring a `human:` id from a login name, because a review is a claim about a person. */
export const REVIEWER_KEY = 'jott.okfReviewer'

/** A line the way it reads, for comparing two versions of a note: no Markdown markers, links reduced to their text,
 *  lower case, single spaces. */
export function plainLine(line: string): string {
  return line
    .replace(/^\s*(?:[-*+]|\d+[.)])\s+(?:\[[ xX]\]\s+)?/, '')
    .replace(/^\s*#{1,6}\s+/, '')
    .replace(/^\s*>\s?/, '')
    .replace(/!?\[\[([^\]|#]*)(?:#([^\]|]*))?(?:\|([^\]]*))?\]\]/g, (_, target: string, heading: string | undefined, label: string | undefined) =>
      label ?? (target || heading || ''),
    )
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/[*_`~\\]/g, '')
    .replace(/\s+/g, ' ')
    .trim()
    .toLowerCase()
}

/** How many lines a frontmatter block at the top takes, both `---` lines included; 0 without one. */
function frontmatterLines(lines: string[]): number {
  if (lines[0]?.trim() !== '---') return 0
  const end = lines.findIndex((line, i) => i > 0 && line.trim() === '---')
  return end < 0 ? 0 : end + 1
}

/** The lines of the original whose words the new version no longer has, by index. Small models summarise when asked to
 *  keep everything, so the review marks these for the person to check — moved, reworded or dropped. Frontmatter lines
 *  are left out (Jott keeps those keys itself), and so are lines too short to mean anything. */
export function missingLines(original: string, converted: string): number[] {
  const lines = original.replace(/\r\n/g, '\n').split('\n')
  const haystack = ` ${converted.replace(/\r\n/g, '\n').split('\n').map(plainLine).filter(Boolean).join(' ')} `
  const skip = frontmatterLines(lines)
  const missing: number[] = []
  lines.forEach((line, i) => {
    if (i < skip) return
    const plain = plainLine(line).replace(/[.:;,!?]+$/, '')
    if (plain.length >= 3 && !haystack.includes(plain)) missing.push(i)
  })
  return missing
}

/** Words in a note's body, below its frontmatter. */
export function bodyWords(text: string): number {
  const body = text.replace(/\r\n/g, '\n').replace(/^---\n[\s\S]*?\n---\n/, '')
  return body.split(/\s+/).filter((w) => w !== '' && !/^[#>*\-|`]+$/.test(w)).length
}

/** A note this long may be more than a small model can rewrite in one answer. */
export const LONG_NOTE_WORDS = 3000

/** Said when the converted note is clearly shorter than the original. Small models summarise when asked to keep
 *  everything, so the person is told before they replace anything. */
export function shrinkWarning(original: string, converted: string): string | null {
  const before = bodyWords(original)
  const after = bodyWords(converted)
  if (before < 40 || after >= before * 0.8) return null
  return `The converted note has ${after} words and the original ${before}. Check that nothing was left out before you replace it.`
}

/** The question before the note leaves the computer: which note, which model, and where that model is. */
export function confirmSentence(name: string, model: string, host: string | null | undefined, place: Place | null | undefined): string {
  return `Jott sends the text of ${name} to ${model}${hostWords(host, place)}, which rewrites it as an Open Knowledge Format concept: frontmatter with a type, a title, a description and tags, and standard links. You review and edit the result, and nothing changes until you accept it.`
}

function hostWords(host: string | null | undefined, place: Place | null | undefined): string {
  return host ? ` at ${host}${place ? ` (${placeWords(place)})` : ''}` : ''
}

/** What "Suggest with AI" in the OKF form says before the note leaves. */
export function suggestSentence(name: string, model: string, host: string | null | undefined, place: Place | null | undefined): string {
  return `Jott sends the text of ${name} to ${model}${hostWords(host, place)} for a type, a title, a description and tags. They fill the form; the note is not rewritten, and nothing changes until you make the concept.`
}

/** What Import as OKF says before the documents leave. */
export function importSentence(count: number, model: string, host: string | null | undefined, place: Place | null | undefined): string {
  const what = count === 1 ? 'the text read from 1 document' : `the text read from ${count} documents`
  return `Jott sends ${what} to ${model}${hostWords(host, place)}, which proposes OKF concepts from it. You review and edit every concept, and nothing is written until you import them.`
}

/** What Cluster notes into OKF bundle says before the selected vault notes leave. */
export function clusterSentence(
  count: number,
  bundle: string,
  model: string,
  host: string | null | undefined,
  place: Place | null | undefined,
): string {
  const what = count === 1 ? '1 note' : `${count} notes`
  return `Jott sends ${what} from this folder to ${model}${hostWords(host, place)}, which clusters and converts ${count === 1 ? 'it' : 'them'} into OKF concepts inside ${bundle}/. You review and edit every concept and destination path before anything is written or archived.`
}

/** Resolves an OKF `sources[].resource` entry (where leading `/` means the bundle root in OKF v0.3 §6.2) into a
 *  vault note/asset path or external URL. */
export function resolveSourceGoal(resource: string, fromRel: string, files: readonly string[]): LinkGoal {
  const raw = resource.trim()
  if (raw === '') return { kind: 'none' }
  if (/^(https?|mailto):/i.test(raw)) return { kind: 'external', url: raw }
  if (raw.startsWith('/')) {
    const sub = raw.replace(/^\/+/, '')
    const parts = fromRel.split('/').slice(0, -1)
    const fileSet = new Set(files)
    for (let depth = parts.length; depth >= 1; depth--) {
      const prefix = parts.slice(0, depth).join('/')
      const candidate = normalise([...prefix.split('/'), ...sub.split('/')])
      if (candidate && (fileSet.has(candidate) || fileSet.has(`${prefix}/index.md`))) {
        return { kind: 'note', rel: candidate }
      }
    }
    const rootCandidate = normalise(sub.split('/'))
    return rootCandidate ? { kind: 'note', rel: rootCandidate } : { kind: 'none' }
  }
  return linkGoal(raw, fromRel)
}

/** How many `[[wikilinks]]` (and `![[embeds]]`) a note has outside fenced and inline code: what "Convert wikilinks"
 *  would touch. */
export function countWikilinks(text: string): number {
  let count = 0
  let fence: string | null = null
  for (const line of text.split(/\r?\n/)) {
    const marker = /^\s{0,3}(`{3,}|~{3,})/.exec(line)?.[1]
    if (marker) {
      if (fence === null) fence = marker[0]
      else if (marker[0] === fence) fence = null
      continue
    }
    if (fence !== null) continue
    count += (line.replace(/`[^`]*`/g, '').match(/\[\[[^\]\n]+\]\]/g) ?? []).length
  }
  return count
}

/** Where "Save as a copy" puts the converted note: beside the original, named so it sorts next to it. */
export function copyPath(rel: string, taken: ReadonlySet<string>): string {
  const slash = rel.lastIndexOf('/')
  const folder = slash < 0 ? '' : rel.slice(0, slash + 1)
  const name = rel.slice(slash + 1)
  const stem = name.toLowerCase().endsWith('.md') ? name.slice(0, -3) : name
  for (let n = 1; ; n++) {
    const candidate = `${folder}${stem} (OKF${n === 1 ? '' : ` ${n}`}).md`
    if (!taken.has(candidate)) return candidate
  }
}
