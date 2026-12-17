/**
 * A note's frontmatter, parsed as what it is. Without this, CodeMirror's markdown parser reads the block at the top of
 * an OKF concept as markdown: the opening `---` is a rule, `tags: [a, b]` holds a link, and the closing `---` turns the
 * line above it into a second-level heading. As one `Frontmatter` node with no inline content, it is drawn as code,
 * and nothing inside it is mistaken for markdown — in the editor or in Live preview.
 *
 * Only a block that opens on the very first line, with a YAML key or comment on the next line, counts, so a note that
 * starts with a horizontal rule stays a note that starts with a horizontal rule. Core uses the same opening rule
 * (`chat::okf::opens_yaml`) and also requires the closing `---`.
 */
import { tags as t } from '@lezer/highlight'
import type { MarkdownConfig } from '@lezer/markdown'

const YAML_KEY = /^([A-Za-z_"'][^:]*:(\s|$)|#)/

export const frontmatter: MarkdownConfig = {
  defineNodes: [
    { name: 'Frontmatter', block: true, style: t.monospace },
    { name: 'FrontmatterMark', style: t.processingInstruction },
  ],
  parseBlock: [
    {
      name: 'Frontmatter',
      before: 'HorizontalRule',
      parse(cx, line) {
        if (cx.lineStart !== 0 || line.text.trimEnd() !== '---' || !YAML_KEY.test(cx.peekLine())) return false
        const marks = [cx.elt('FrontmatterMark', 0, 3)]
        let end = line.text.length
        while (cx.nextLine()) {
          end = cx.lineStart + line.text.length
          if (line.text.trimEnd() === '---') {
            marks.push(cx.elt('FrontmatterMark', cx.lineStart, cx.lineStart + 3))
            cx.nextLine()
            break
          }
        }
        cx.addElement(cx.elt('Frontmatter', 0, end, marks))
        return true
      },
    },
  ],
}
