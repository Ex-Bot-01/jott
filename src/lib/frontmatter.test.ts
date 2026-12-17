import { describe, expect, it } from 'vitest'
import { EditorState } from '@codemirror/state'
import { markdown } from '@codemirror/lang-markdown'
import { ensureSyntaxTree } from '@codemirror/language'
import { frontmatter } from './frontmatter'

function nodes(doc: string): string[] {
  const state = EditorState.create({ doc, extensions: [markdown({ extensions: [frontmatter] })] })
  const names: string[] = []
  ensureSyntaxTree(state, doc.length, 5_000)!.iterate({ enter: (n) => void names.push(n.name) })
  return names
}

describe('frontmatter in the editor', () => {
  it('is one node, with nothing inside it read as markdown', () => {
    const names = nodes('---\ntype: Idea\ntags: [a, b]\n---\n\n# Title\n')
    expect(names).toContain('Frontmatter')
    expect(names.filter((n) => n === 'FrontmatterMark')).toHaveLength(2)
    expect(names).not.toContain('SetextHeading2')
    expect(names).not.toContain('Link')
    expect(names).toContain('ATXHeading1')
  })

  it('leaves a note that starts with a rule, or has a rule later, alone', () => {
    expect(nodes('---\n\nText\n')).not.toContain('Frontmatter')
    expect(nodes('Text\n\n---\ntype: x\n---\n')).not.toContain('Frontmatter')
  })
})
