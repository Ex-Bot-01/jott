/**
 * Markdown that reads like markdown, while still being the text you type — the Styled view, and the base of Live
 * preview (which hides the markers this style fades; `livePreview.ts`).
 *
 * The rendered note itself is a separate view (Reading, and the right half of Split), drawn from HTML that core
 * renders and sanitises (`render.rs`). This style needs no renderer: headings take size, `**this**` goes bold with its
 * asterisks faded, inline code gets a tint, links get an underline. The bytes in the buffer never change, so nothing
 * can drift out of sync with the file, and a note that is 40 KB of nested lists still costs one parse.
 *
 * The classes live here rather than inline so the pairing between a token and its class is testable, and so
 * `Editor.svelte` can stay about editing.
 */
import { HighlightStyle } from '@codemirror/language'
import { tags as t } from '@lezer/highlight'

/** Every class this style uses. `Editor.svelte` must style each one — a test refuses the difference, because
 *  a class with no rule behind it renders as plain text and looks like the feature was never built. */
export const MARKDOWN_CLASSES = {
  heading1: 'md-h1',
  heading2: 'md-h2',
  heading3: 'md-h3',
  heading4: 'md-h4',
  heading5: 'md-h5',
  heading6: 'md-h6',
  strong: 'md-strong',
  emphasis: 'md-em',
  strike: 'md-strike',
  code: 'md-code',
  link: 'md-link',
  quote: 'md-quote',
  list: 'md-list',
  /** The markers themselves: `#`, `**`, `` ` ``, `>`. */
  meta: 'md-meta',
} as const

export const markdownStyle = HighlightStyle.define([
  { tag: t.heading1, class: MARKDOWN_CLASSES.heading1 },
  { tag: t.heading2, class: MARKDOWN_CLASSES.heading2 },
  { tag: t.heading3, class: MARKDOWN_CLASSES.heading3 },
  { tag: t.heading4, class: MARKDOWN_CLASSES.heading4 },
  { tag: t.heading5, class: MARKDOWN_CLASSES.heading5 },
  { tag: t.heading6, class: MARKDOWN_CLASSES.heading6 },
  { tag: t.strong, class: MARKDOWN_CLASSES.strong },
  { tag: t.emphasis, class: MARKDOWN_CLASSES.emphasis },
  { tag: t.strikethrough, class: MARKDOWN_CLASSES.strike },
  { tag: t.monospace, class: MARKDOWN_CLASSES.code },
  { tag: [t.link, t.url], class: MARKDOWN_CLASSES.link },
  { tag: t.quote, class: MARKDOWN_CLASSES.quote },
  { tag: t.list, class: MARKDOWN_CLASSES.list },
  // Faded rather than hidden, in this style. Hiding is Live preview's job, and it does it with decorations that
  // come back on the caret's lines, so the Styled view remains for anyone who wants every byte on screen.
  { tag: [t.meta, t.processingInstruction], class: MARKDOWN_CLASSES.meta },
])

/** The raw markdown, for the Source and Split modes: one size, one face, colour only — so the text looks like the
 *  file, and a heading is a line that starts with `#` rather than a bigger line. Inline styles rather than classes,
 *  because nothing here should be reachable from the stylesheet's `md-` rules. */
export const sourceStyle = HighlightStyle.define([
  { tag: t.heading, color: 'var(--accent)', fontWeight: '600' },
  { tag: [t.strong], fontWeight: '700' },
  { tag: [t.emphasis], fontStyle: 'italic' },
  { tag: [t.strikethrough], textDecoration: 'line-through' },
  { tag: [t.link, t.url], color: 'var(--accent)' },
  { tag: [t.quote], color: 'var(--muted)' },
  { tag: [t.monospace], color: 'color-mix(in srgb, var(--ink) 80%, var(--accent))' },
  { tag: [t.meta, t.processingInstruction], color: 'var(--faint)' },
])
