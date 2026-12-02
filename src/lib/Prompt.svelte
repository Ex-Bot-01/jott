<script lang="ts" module>
  export type Dialog = {
    kind: 'new' | 'rename' | 'folder' | 'move'
    value: string
    folder?: string
    /** Why this cannot be done yet. The card stays up with what was typed, and submitting sends nothing. */
    blocked?: string | null
    rel?: string
    /** The move card's second half: a destination that does not exist yet. */
    newFolder?: string
  }
</script>

<script lang="ts">
  // Every question the window asks — new note, new folder, rename, move, trash — as one small card over a dimmed
  // window. The page underneath never moves. What happens on submit is the window's business; this draws the question.


  let {
    dialog = $bindable(),
    trash = null,
    said = null,
    folders = [],
    onsubmit,
    oncancel,
    onpickfolder,
    oncreateandmove,
    ontrash,
  }: {
    dialog: Dialog | null
    /** A note waiting for "move to trash?" to be answered. */
    trash?: string | null
    said?: string | null
    folders?: string[]
    onsubmit: () => void
    oncancel: () => void
    onpickfolder: () => void
    oncreateandmove: () => void
    ontrash: (rel: string) => void
  } = $props()

  /** The field takes the caret with its text selected, so a suggested name is one Enter away. */
  function focusField(node: HTMLInputElement | HTMLSelectElement | HTMLButtonElement) {
    node.focus()
    if (node instanceof HTMLInputElement) node.select()
  }

  const title = $derived(
    dialog === null
      ? ''
      : dialog.kind === 'new'
        ? 'New note'
        : dialog.kind === 'folder'
          ? 'New folder'
          : dialog.kind === 'move'
            ? 'Move to'
            : 'Rename',
  )
</script>

{#if dialog || trash}
  <div class="scrim" role="presentation" onclick={oncancel}></div>
{/if}

{#if dialog}
  <form
    class="ask card"
    data-testid="prompt"
    aria-label={title}
    onsubmit={(event) => {
      event.preventDefault()
      onsubmit()
    }}
  >
    {#if dialog.blocked}
      <p class="warn" role="alert" data-testid="create-blocked">
        {dialog.blocked}
        <button type="button" data-testid="dialog-open-folder" onclick={onpickfolder}>Choose a folder</button>
      </p>
    {/if}
    {#if said !== null}<p class="warn" role="alert" data-testid="dialog-said">{said}</p>{/if}
    {#if dialog.kind === 'move'}
      <label for="rel">Move <b>{dialog.rel}</b> into</label>
      <select id="rel" bind:value={dialog.value} use:focusField>
        {#each folders as folder (folder)}
          <option value={folder}>{folder === '' ? 'the vault root' : folder}</option>
        {/each}
      </select>
      <span class="new-folder">
        <label for="newfolder">…or a new folder</label>
        <input
          id="newfolder"
          type="text"
          data-testid="new-folder-name"
          bind:value={dialog.newFolder}
          placeholder="ideas"
          spellcheck="false"
          autocomplete="off"
        />
        <button type="button" data-testid="create-and-move" onclick={oncreateandmove}>create and move</button>
      </span>
    {:else}
      <label for="rel">
        {dialog.kind === 'new'
          ? dialog.folder
            ? `New note in ${dialog.folder.replace(/\/$/, '')}`
            : 'New note, in a path from the vault root'
          : dialog.kind === 'folder'
            ? dialog.folder
              ? `New folder in ${dialog.folder.replace(/\/$/, '')}`
              : 'New folder'
            : 'Rename to'}
      </label>
      <input id="rel" bind:value={dialog.value} spellcheck="false" autocomplete="off" use:focusField />
    {/if}
    <span class="buttons">
      <button type="button" onclick={oncancel}>Cancel</button>
      <button type="submit" class="primary">{dialog.kind === 'new' || dialog.kind === 'folder' ? 'Create' : dialog.kind === 'move' ? 'Move' : 'Rename'}</button>
    </span>
  </form>
{:else if trash}
  <div class="ask card" role="alertdialog" aria-label="Move to trash" data-testid="confirm-trash">
    <p>Move <code>{trash}</code> to the trash? np drops it from the index on the next pass.</p>
    <span class="buttons">
      <button type="button" onclick={oncancel}>Keep it</button>
      <button type="button" class="primary" use:focusField onclick={() => trash && ontrash(trash)}>Trash it</button>
    </span>
  </div>
{/if}

<style>
  .ask {
    position: fixed;
    top: 20vh;
    left: 50%;
    transform: translateX(-50%);
    width: min(440px, 92vw);
    padding: 16px;
    display: grid;
    gap: 8px;
    z-index: 41;
  }
  label {
    font-size: 12.5px;
    color: var(--muted);
  }
  input,
  select {
    width: 100%;
    box-sizing: border-box;
    height: 34px;
    padding: 6px 10px;
  }
  input:focus,
  select:focus {
    outline: none;
    border-color: var(--accent);
    box-shadow: 0 0 0 3px var(--accent-soft);
  }
  .new-folder {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 4px 8px;
    align-items: center;
    margin-top: 4px;
  }
  .new-folder label {
    grid-column: 1 / -1;
  }
  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 6px;
  }
  p {
    margin: 0;
  }
  .warn {
    color: #b8863b;
    font-size: 12.5px;
    display: flex;
    gap: 8px;
    align-items: center;
    flex-wrap: wrap;
  }
  code {
    word-break: break-all;
  }
</style>
