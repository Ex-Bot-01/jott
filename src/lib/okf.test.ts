import { describe, expect, it } from 'vitest'
import {
  bodyWords,
  clusterSentence,
  confirmSentence,
  copyPath,
  countWikilinks,
  missingLines,
  plainLine,
  resolveSourceGoal,
  shrinkWarning,
} from './okf'

describe('the review of a converted note', () => {
  it('reads a line without its Markdown, so a reformatted line still matches', () => {
    expect(plainLine('- [ ] send **slides** ^t-1a2b')).toBe('send slides ^t-1a2b')
    expect(plainLine('## Talked about [[Data Platform|the platform]]')).toBe('talked about the platform')
    expect(plainLine('See [field log](field-log/2026-11-14.md).')).toBe('see field log.')
  })

  it('marks the lines of the original the new version no longer has', () => {
    const original = [
      'Call with Anna 09.11',
      'talked about [[Data Platform]], she wants a demo next week',
      'budget is 40k, ask Wolfgang',
      '- [ ] send slides ^t-1a2b',
      '',
      '-',
    ].join('\n')
    const converted = [
      '---',
      'type: Meeting Notes',
      'title: "Call with Anna 09.11"',
      '---',
      '# Call with Anna 09.11',
      'Talked about [Data Platform](../projects/Data%20Platform.md), she wants a demo next week.',
      '## Tasks',
      '- [ ] send slides ^t-1a2b',
    ].join('\n')
    expect(missingLines(original, converted), 'only the dropped budget line').toEqual([2])
    expect(missingLines(original, `${converted}\nBudget is 40k, ask Wolfgang.`)).toEqual([])
  })

  it('leaves the original’s frontmatter out, since Jott keeps those keys itself', () => {
    expect(missingLines('---\naliases: [kestrel]\n---\nThe kestrel sat there.', '---\ntype: Idea\n---\nThe kestrel sat there.')).toEqual([])
  })
})

describe('converting a note to OKF', () => {
  it('counts the words of the body, not of the frontmatter', () => {
    expect(bodyWords('---\ntype: Idea\ntitle: A long title here\n---\n\n# Garden\n\nTomatoes and beans.\n')).toBe(4)
  })

  it('warns when the converted note is clearly shorter than the original', () => {
    const original = Array.from({ length: 100 }, (_, i) => `word${i}`).join(' ')
    const kept = `---\ntype: Idea\n---\n${original}`
    const summarised = `---\ntype: Idea\n---\n${original.split(' ').slice(0, 50).join(' ')}`
    expect(shrinkWarning(original, kept)).toBeNull()
    expect(shrinkWarning(original, summarised)).toBe(
      'The converted note has 50 words and the original 100. Check that nothing was left out before you replace it.',
    )
    expect(shrinkWarning('a short note', '---\ntype: Idea\n---\nshort'), 'a short note is not measured').toBeNull()
  })

  it('names the note, the model and where it runs before anything is sent', () => {
    expect(confirmSentence('Notes', 'deepseek-v4', 'api.example.com', 'internet')).toContain(
      'Jott sends the text of Notes to deepseek-v4 at api.example.com (on the internet)',
    )
  })

  it('puts a copy beside the original under a name that is free', () => {
    expect(copyPath('work/Notes.md', new Set())).toBe('work/Notes (OKF).md')
    expect(copyPath('Notes.md', new Set(['Notes (OKF).md']))).toBe('Notes (OKF 2).md')
  })

  it('counts the wikilinks a conversion would change, not the ones shown as code', () => {
    const text = 'See [[Data Platform|the platform]] and [[Inbox]].\r\nInline `[[not a link]]` stays.\r\n```\n[[in a fence]]\n```\n'
    expect(countWikilinks(text)).toBe(2)
  })

  it('resolves bundle-root sources[].resource paths to the archived original inside that bundle', () => {
    const files = [
      'knowledge/index.md',
      'knowledge/meetings/call-with-anna.md',
      'knowledge/references/originals/call-with-anna.md.txt',
    ]
    expect(
      resolveSourceGoal('/references/originals/call-with-anna.md.txt', 'knowledge/meetings/call-with-anna.md', files),
    ).toEqual({
      kind: 'note',
      rel: 'knowledge/references/originals/call-with-anna.md.txt',
    })
    expect(
      resolveSourceGoal('https://example.com/spec', 'knowledge/meetings/call-with-anna.md', files),
    ).toEqual({
      kind: 'external',
      url: 'https://example.com/spec',
    })
  })

  it('names the note count, target bundle, model and host before batch clustering', () => {
    expect(clusterSentence(4, 'knowledge', 'qwen3', 'localhost:11434', 'thisComputer')).toContain(
      'Jott sends 4 notes from this folder to qwen3 at localhost:11434 (on this computer), which clusters and converts them into OKF concepts inside knowledge/.',
    )
  })
})
