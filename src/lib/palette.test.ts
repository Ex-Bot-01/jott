import { describe, expect, it } from 'vitest'
import {
  commandList,
  displayName,
  filterCommands,
  folderOf,
  matchImages,
  matchNames,
  matchTags,
  parseQuery,
  parseSearchPrefix,
  stepSelection,
  type CommandFacts,
} from './palette'
import type { NodeEntry } from './ipc'

const node = (rel: string, mtimeMs = 0, kind: NodeEntry['kind'] = 'Note'): NodeEntry =>
  ({ rel, kind, size: 1, mtimeMs, state: null }) as NodeEntry

describe('parseQuery', () => {
  it('reads a leading > as commands', () => {
    expect(parseQuery('> mov')).toEqual({ mode: 'commands', text: 'mov' })
    expect(parseQuery('  >')).toEqual({ mode: 'commands', text: '' })
  })
  it('reads anything else as a search', () => {
    expect(parseQuery(' kestrel ')).toEqual({ mode: 'search', text: 'kestrel' })
    expect(parseQuery('a > b')).toEqual({ mode: 'search', text: 'a > b' })
  })
})

describe('displayName and folderOf', () => {
  it('drops .md and nothing else', () => {
    expect(displayName('field-log/kestrel.md')).toBe('kestrel')
    expect(displayName('NOTES.MD')).toBe('NOTES')
    expect(displayName('scratch.txt')).toBe('scratch.txt')
    expect(displayName('a/photo.png')).toBe('photo.png')
  })
  it('gives the folder without its slash', () => {
    expect(folderOf('a/b/c.md')).toBe('a/b')
    expect(folderOf('c.md')).toBe('')
  })
})

describe('matchNames', () => {
  const nodes = [
    node('stormcock.md', 5),
    node('kestrel.md', 1),
    node('field-log/kestrel-sightings.md', 9),
    node('birds/old-kestrel.md', 3),
    node('field-log', 0, 'Folder'),
    node('kestrel.png', 0, 'Image'),
    node('notes/about kestrels/a.md', 2),
  ]
  it('puts a name that starts with the word first, then a word start, then anywhere', () => {
    expect(matchNames(nodes, 'kes').map((h) => h.rel)).toEqual([
      'field-log/kestrel-sightings.md',
      'kestrel.md',
      'birds/old-kestrel.md',
      'notes/about kestrels/a.md',
    ])
  })
  it('offers only things that open in the editor', () => {
    expect(matchNames(nodes, 'kestrel').some((h) => h.rel === 'kestrel.png' || h.rel === 'field-log')).toBe(false)
  })
  it('wants every word, in the name or its folder', () => {
    expect(matchNames(nodes, 'field kes').map((h) => h.rel)).toEqual(['field-log/kestrel-sightings.md'])
  })
  it('answers nothing for nothing typed, and keeps to the limit', () => {
    expect(matchNames(nodes, '  ')).toEqual([])
    expect(matchNames(nodes, 'k', 2)).toHaveLength(2)
  })
  it('says the name and folder the palette shows', () => {
    expect(matchNames(nodes, 'sight')[0]).toEqual({ rel: 'field-log/kestrel-sightings.md', name: 'kestrel-sightings', folder: 'field-log' })
  })
})

describe('commandList', () => {
  const base: CommandFacts = { vaultOpen: true, noteEditable: true, noteOpen: true, versionsOn: true, canAllowEmbeddings: false, recents: [] }
  const ids = (facts: CommandFacts) => commandList(facts).map((c) => c.id)

  it('offers note commands only with a note of your own open', () => {
    expect(ids(base)).toEqual(expect.arrayContaining(['rename', 'move', 'delete', 'versions', 'close']))
    const catalogue = ids({ ...base, noteEditable: false })
    expect(catalogue).not.toContain('rename')
    expect(catalogue).toContain('close')
    expect(ids({ ...base, noteEditable: false, noteOpen: false })).not.toContain('close')
  })
  it('offers the chat only with a folder to ask about', () => {
    expect(commandList(base).find((c) => c.id === 'chat')).toEqual({ id: 'chat', label: 'Ask your notes', keys: 'Ctrl L' })
    expect(ids({ ...base, vaultOpen: false, noteEditable: false, noteOpen: false })).not.toContain('chat')
  })
  it('offers versions only where they are switched on', () => {
    expect(ids({ ...base, versionsOn: false })).not.toContain('versions')
  })
  it('offers every view but the current one, and making a concept only for a note of your own', () => {
    const list = ids({ ...base, view: { mode: 'split', toolbar: true } })
    expect(list).toEqual(expect.arrayContaining(['view:live', 'view:styled', 'view:source', 'view:reading', 'toggle-toolbar', 'make-okf']))
    expect(list).not.toContain('view:split')
    expect(ids({ ...base, noteEditable: false, view: { mode: 'live', toolbar: false } })).not.toContain('make-okf')
    expect(ids({ ...base, noteOpen: false, noteEditable: false })).not.toContain('view:reading')
  })
  it('offers creating and indexing only with a folder open', () => {
    const none = ids({ ...base, vaultOpen: false, noteEditable: false, noteOpen: false })
    expect(none).not.toContain('new-note')
    expect(none).not.toContain('okf-import')
    expect(none).not.toContain('index-now')
    expect(none).toContain('open-folder')
    expect(none).toContain('settings')
  })
  it('lists each recent folder and the embeddings answer when there is one', () => {
    const list = commandList({ ...base, canAllowEmbeddings: true, recents: [{ path: 'D:\\old', name: 'old' }] })
    expect(list.find((c) => c.id === 'recent:D:\\old')?.label).toBe('Open recent: old')
    expect(list.some((c) => c.id === 'allow-embeddings')).toBe(true)
  })
})

describe('filterCommands', () => {
  const list = commandList({ vaultOpen: true, noteEditable: true, noteOpen: true, versionsOn: false, canAllowEmbeddings: false, recents: [] })
  it('keeps commands that hold every word', () => {
    expect(filterCommands(list, 'mov').map((c) => c.id)).toEqual(['move', 'delete'])
    expect(filterCommands(list, 'new fold').map((c) => c.id)).toEqual(['new-folder'])
  })
  it('keeps them all for nothing typed', () => {
    expect(filterCommands(list, '')).toBe(list)
  })
})

describe('stepSelection', () => {
  it('wraps both ways', () => {
    expect(stepSelection(0, -1, 3)).toBe(2)
    expect(stepSelection(2, 1, 3)).toBe(0)
    expect(stepSelection(1, 1, 3)).toBe(2)
    expect(stepSelection(4, 1, 0)).toBe(0)
  })
})

describe('explicit image and #tag search helpers', () => {
  it('recognises image: and #tag prefixes without breaking normal queries', () => {
    expect(parseSearchPrefix('image: kestrel')).toEqual({ impliedScope: 'images', cleanQuery: 'kestrel' })
    expect(parseSearchPrefix('#birds')).toEqual({ impliedScope: 'tags', cleanQuery: 'birds' })
    expect(parseSearchPrefix('normal query')).toEqual({ impliedScope: null, cleanQuery: 'normal query' })
  })

  it('matches images by filename, folder, or markdown alt caption', () => {
    const catalog = [
      {
        rel: 'assets/photo-01.png',
        name: 'photo-01.png',
        size: 100,
        mtimeMs: 5,
        altTexts: ['Kestrel perched on gatepost'],
        linkedNotes: ['field-log/sightings.md'],
      },
    ]
    expect(matchImages(catalog, [], 'gatepost').map((i) => i.rel)).toEqual(['assets/photo-01.png'])
    expect(matchImages(catalog, [], 'photo').map((i) => i.rel)).toEqual(['assets/photo-01.png'])
    expect(matchImages(catalog, [], 'missing')).toEqual([])
  })

  it('ranks tags that start with the query ahead of substring matches', () => {
    const tags = [
      { tag: 'work-birds', count: 5, notes: ['a.md'] },
      { tag: 'birds', count: 2, notes: ['b.md'] },
    ]
    expect(matchTags(tags, '#bird').map((t) => t.tag)).toEqual(['birds', 'work-birds'])
  })
})
