import { describe, expect, it } from 'vitest'
import {
  canGoBack,
  canGoForward,
  EMPTY_NAV,
  extractHeadings,
  findInText,
  pushNav,
  removeFromNav,
  renameInNav,
  stepNav,
} from './navHistory'
import { formatImageMarkdown, isRasterImageName, relativeVaultLink } from './vaultImages'

describe('navigation history stack', () => {
  it('steps back and forward, truncating forward entries when a new note is opened', () => {
    let nav = pushNav(EMPTY_NAV, 'a.md')
    nav = pushNav(nav, 'b.md')
    nav = pushNav(nav, 'c.md')
    expect(canGoBack(nav)).toBe(true)
    expect(canGoForward(nav)).toBe(false)

    const back1 = stepNav(nav, -1)
    expect(back1.rel).toBe('b.md')
    nav = back1.stack
    expect(canGoForward(nav)).toBe(true)

    // Opening a new note from the middle truncates `c.md`.
    nav = pushNav(nav, 'd.md')
    expect(canGoForward(nav)).toBe(false)
    expect(stepNav(nav, -1).rel).toBe('b.md')
  })

  it('updates renamed and deleted paths in history', () => {
    let nav = pushNav(pushNav(EMPTY_NAV, 'work/old.md'), 'inbox.md')
    nav = renameInNav(nav, 'work', 'archive')
    expect(stepNav(nav, -1).rel).toBe('archive/old.md')
    nav = removeFromNav(nav, 'archive')
    expect(nav.entries).toEqual(['inbox.md'])
  })
})

describe('heading outline and in-note find', () => {
  it('extracts ATX headings while skipping frontmatter and code fences', () => {
    const md = '---\ntype: Note\n# ignored\n---\n# Title\n\n```sh\n# comment\n```\n\n## Section **One**\n'
    expect(extractHeadings(md)).toEqual([
      { line: 5, level: 1, text: 'Title' },
      { line: 11, level: 2, text: 'Section One' },
    ])
  })

  it('finds case-insensitive literal matches with 1-based line numbers', () => {
    const hits = findInText('First line\nSecond Kestrel line\nkestrel again', 'kestrel')
    expect(hits).toEqual([
      { from: 18, to: 25, line: 2 },
      { from: 31, to: 38, line: 3 },
    ])
  })
})

describe('vault image path helpers', () => {
  it('computes relative links from root or nested notes to assets/', () => {
    expect(relativeVaultLink('inbox.md', 'assets/diagram.png')).toBe('assets/diagram.png')
    expect(relativeVaultLink('daily/2026-12-17.md', 'assets/my diagram.png')).toBe('../assets/my%20diagram.png')
    expect(relativeVaultLink('a/b/c.md', 'a/assets/pic.jpg')).toBe('../assets/pic.jpg')
    expect(formatImageMarkdown('My [Diagram]', '../assets/pic.png')).toBe('![My  Diagram](../assets/pic.png)')
    expect(isRasterImageName('foo.PNG')).toBe(true)
    expect(isRasterImageName('foo.svg')).toBe(false)
  })
})
