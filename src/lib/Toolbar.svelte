<script lang="ts">
  // The formatting toolbar above the note. Every button writes plain, portable markdown — CommonMark with GFM tables
  // and footnotes, which is what OKF reads — through the same pure modules the selection bubble uses
  // (`markdownEdit.ts`, `markdownInsert.ts`), so a button cannot write anything a test has not seen.

  import type { MarkKind } from './markdownEdit'
  import type { BlockKind } from './markdownInsert'

  let {
    marks = [],
    heading = 0,
    disabled = false,
    onmark,
    onstrike,
    onblock,
    onheading,
    onundo,
    onredo,
  }: {
    /** The marks holding the caret, from `activeMarks`. */
    marks?: MarkKind[]
    /** The caret line's heading level, 0 for a paragraph. */
    heading?: number
    disabled?: boolean
    onmark: (kind: MarkKind) => void
    onstrike: () => void
    onblock: (kind: BlockKind) => void
    onheading: (level: number) => void
    onundo: () => void
    onredo: () => void
  } = $props()

  type Button =
    | { kind: 'mark'; mark: MarkKind; label: string; title: string }
    | { kind: 'block'; block: BlockKind; label: string; title: string }
    | { kind: 'strike'; label: string; title: string }
    | { kind: 'gap' }

  const BUTTONS: Button[] = [
    { kind: 'mark', mark: 'bold', label: 'B', title: 'Bold (Ctrl+B)' },
    { kind: 'mark', mark: 'italic', label: 'I', title: 'Italic (Ctrl+I)' },
    { kind: 'strike', label: 'S', title: 'Strikethrough' },
    { kind: 'mark', mark: 'code', label: '</>', title: 'Inline code (Ctrl+E)' },
    { kind: 'mark', mark: 'link', label: 'Link', title: 'Link (Ctrl+K)' },
    { kind: 'gap' },
    { kind: 'mark', mark: 'bullet', label: '•', title: 'Bulleted list' },
    { kind: 'block', block: 'numbered', label: '1.', title: 'Numbered list' },
    { kind: 'mark', mark: 'task', label: '☐', title: 'Task (Ctrl+Enter ticks it)' },
    { kind: 'block', block: 'quote', label: '❝', title: 'Quote' },
    { kind: 'gap' },
    { kind: 'block', block: 'codeblock', label: '{ }', title: 'Code block' },
    { kind: 'block', block: 'table', label: 'Table', title: 'Table' },
    { kind: 'block', block: 'footnote', label: 'Fn', title: 'Footnote — a reference here, its text at the end of the note' },
    { kind: 'block', block: 'rule', label: '—', title: 'Horizontal rule' },
  ]

  const LEVELS = [
    { value: 0, label: 'Text' },
    { value: 1, label: 'Heading 1' },
    { value: 2, label: 'Heading 2' },
    { value: 3, label: 'Heading 3' },
    { value: 4, label: 'Heading 4' },
    { value: 5, label: 'Heading 5' },
    { value: 6, label: 'Heading 6' },
  ]

  function press(button: Button) {
    if (button.kind === 'mark') onmark(button.mark)
    else if (button.kind === 'block') onblock(button.block)
    else if (button.kind === 'strike') onstrike()
  }
</script>

<!-- `mousedown` is stopped so a press keeps the editor's selection, which is what every button acts on. -->
<div
  class="toolbar"
  role="toolbar"
  aria-label="Formatting"
  data-testid="toolbar"
  tabindex="-1"
  onmousedown={(event) => {
    if (!(event.target instanceof HTMLSelectElement)) event.preventDefault()
  }}
>
  <button type="button" title="Undo (Ctrl+Z)" aria-label="Undo" {disabled} onclick={onundo}>↶</button>
  <button type="button" title="Redo (Ctrl+Y)" aria-label="Redo" {disabled} onclick={onredo}>↷</button>
  <span class="gap"></span>
  <select
    data-testid="toolbar-heading"
    title="Paragraph or heading"
    aria-label="Paragraph or heading"
    {disabled}
    value={heading}
    onchange={(event) => onheading(Number((event.currentTarget as HTMLSelectElement).value))}
  >
    {#each LEVELS as level (level.value)}
      <option value={level.value}>{level.label}</option>
    {/each}
  </select>
  {#each BUTTONS as button, i (i)}
    {#if button.kind === 'gap'}
      <span class="gap"></span>
    {:else}
      <button
        type="button"
        data-tool={button.kind === 'mark' ? button.mark : button.kind === 'block' ? button.block : 'strike'}
        title={button.title}
        aria-label={button.title}
        aria-pressed={button.kind === 'mark' ? marks.includes(button.mark) : undefined}
        {disabled}
        onclick={() => press(button)}>{button.label}</button>
    {/if}
  {/each}
</div>

<style>
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px;
    padding: 4px 10px;
    border-bottom: 1px solid var(--line);
    background: var(--paper);
    font-size: 12.5px;
  }
  button,
  select {
    min-width: 1.9rem;
    height: 1.75rem;
    padding: 0 0.45rem;
    border: 0;
    border-radius: 5px;
    background: none;
    color: var(--ink);
    font: inherit;
    line-height: 1;
  }
  select {
    min-width: 6.5rem;
    border: 1px solid var(--line);
  }
  button:hover:not(:disabled),
  select:hover:not(:disabled) {
    background: var(--hover);
  }
  button[aria-pressed='true'] {
    background: var(--selected);
    box-shadow: inset 0 0 0 1px var(--line-strong);
  }
  button:disabled,
  select:disabled {
    opacity: 0.45;
  }
  button:focus-visible,
  select:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
  button[data-tool='bold'] {
    font-weight: 700;
  }
  button[data-tool='italic'] {
    font-style: italic;
  }
  button[data-tool='strike'] {
    text-decoration: line-through;
  }
  button[data-tool='code'],
  button[data-tool='codeblock'] {
    font-family: ui-monospace, 'Cascadia Mono', Consolas, monospace;
  }
  .gap {
    width: 1px;
    height: 1.1rem;
    margin: 0 5px;
    background: var(--line);
  }
</style>
