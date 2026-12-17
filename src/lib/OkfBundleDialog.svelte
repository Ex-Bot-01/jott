<script lang="ts">
  // OKF bundle: a folder in this vault whose index.md says `okf_version`. Jott writes its index.md and log.md, checks it
  // the way the official validator does, and regenerates the index files it wrote. The vault itself is never made a
  // bundle: np keeps its own INDEX.md at the vault's top, and on Windows that is the same file as index.md.

  import { onMount } from 'svelte'
  import * as ipc from './ipc'
  import type { OkfBundle, OkfReport } from './ipc'

  let {
    folders,
    current = null,
    onopen,
    onchanged,
    onclose,
  }: {
    /** Every folder in the vault, for choosing where a new bundle goes. */
    folders: string[]
    /** The open note, so its bundle is shown first. */
    current?: string | null
    onopen: (rel: string) => void
    onchanged: () => void
    onclose: () => void
  } = $props()

  let bundles = $state<OkfBundle[] | null>(null)
  let creating = $state(false)
  let form = $state({ folder: 'knowledge', title: '', description: '', license: '' })
  let reports = $state<Record<string, OkfReport>>({})
  let busy = $state<string | null>(null)
  let error = $state<string | null>(null)
  let said = $state<string | null>(null)
  let dialog = $state<HTMLElement>()

  const message = (e: unknown) => (e as { message?: string })?.message ?? String(e)
  const inside = (b: OkfBundle) => current !== null && current.startsWith(`${b.rel}/`)

  onMount(async () => {
    dialog?.focus()
    await load()
  })

  async function load() {
    try {
      const found = await ipc.okfBundles()
      bundles = [...found].sort((a, b) => Number(inside(b)) - Number(inside(a)) || a.rel.localeCompare(b.rel))
      creating = bundles.length === 0
    } catch (e) {
      error = message(e)
      bundles = []
    }
  }

  async function create() {
    busy = 'create'
    error = null
    try {
      const made = await ipc.okfBundleInit({
        folder: form.folder.trim().replace(/^\/+|\/+$/g, ''),
        title: form.title.trim(),
        description: form.description.trim(),
        license: form.license.trim() || null,
      })
      said = `Created the bundle ${made.rel}: its index.md and log.md are written.`
      creating = false
      onchanged()
      await load()
    } catch (e) {
      error = message(e)
    } finally {
      busy = null
    }
  }

  async function check(rel: string) {
    busy = `check:${rel}`
    error = null
    try {
      reports = { ...reports, [rel]: await ipc.okfBundleCheck(rel) }
    } catch (e) {
      error = message(e)
    } finally {
      busy = null
    }
  }

  async function refreshIndexes(rel: string) {
    busy = `refresh:${rel}`
    error = null
    try {
      const written = await ipc.okfBundleRefresh(rel)
      said = written.length === 0 ? 'The index files were already up to date.' : `Rewrote ${written.join(', ')}.`
      onchanged()
    } catch (e) {
      error = message(e)
    } finally {
      busy = null
    }
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.preventDefault()
      event.stopPropagation()
      onclose()
    }
  }
</script>

<div class="scrim" role="presentation" onclick={onclose}></div>
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class="sheet card" role="dialog" aria-modal="true" aria-label="OKF bundle" data-testid="okf-bundle-dialog" tabindex="-1" bind:this={dialog} {onkeydown}>
  <header>
    <h2>OKF bundles in this folder</h2>
    <button type="button" class="flat" data-testid="okf-bundle-close" onclick={onclose}>Close</button>
  </header>
  <p class="quiet">
    A bundle is a folder of concepts that other tools and agents can read as one knowledge base. Notes outside a bundle
    stay plain Markdown.
  </p>

  {#if bundles === null}
    <p class="quiet">Looking for bundles…</p>
  {:else}
    {#each bundles as bundle (bundle.rel)}
      {@const report = reports[bundle.rel]}
      <section class="bundle" data-testid="okf-bundle" data-rel={bundle.rel}>
        <div class="row">
          <b>{bundle.title ?? bundle.rel}</b>
          <code>{bundle.rel}/</code>
          <span class="quiet">OKF {bundle.okfVersion ?? '?'}</span>
          <span class="grow"></span>
          <button type="button" data-testid="okf-bundle-check" disabled={busy !== null} onclick={() => void check(bundle.rel)}>Check</button>
          <button type="button" data-testid="okf-bundle-refresh" disabled={busy !== null} onclick={() => void refreshIndexes(bundle.rel)}>Refresh indexes</button>
          <button type="button" onclick={() => onopen(bundle.rel ? `${bundle.rel}/index.md` : 'index.md')}>Open index.md</button>
        </div>
        {#if bundle.description}<p class="quiet">{bundle.description}</p>{/if}
        {#if report}
          <p class="summary" data-testid="okf-bundle-summary" data-ok={report.errors === 0 && report.warnings === 0}>
            {report.concepts} concept{report.concepts === 1 ? '' : 's'}, {report.filesChecked} files checked:
            {report.errors} error{report.errors === 1 ? '' : 's'}, {report.warnings} warning{report.warnings === 1 ? '' : 's'}, {report.info} info.
            {report.errors === 0 ? 'The bundle is conformant.' : 'The bundle is not conformant yet.'}
          </p>
          {#if report.findings.length > 0}
            <ul class="findings">
              {#each report.findings as finding, i (i)}
                <li data-level={finding.level}>
                  <span class="code">{finding.code}</span>
                  {#if finding.path}
                    <button type="button" class="link" onclick={() => onopen(finding.path)}>{finding.path.startsWith(`${bundle.rel}/`) ? finding.path.slice(bundle.rel.length + 1) : finding.path}{finding.line ? `:${finding.line}` : ''}</button>
                  {/if}
                  <span>{finding.message}</span>
                </li>
              {/each}
            </ul>
          {/if}
        {/if}
      </section>
    {/each}

    {#if creating}
      <form class="create" data-testid="okf-bundle-create" onsubmit={(event) => (event.preventDefault(), void create())}>
        <h3>New bundle</h3>
        <label>
          <span>Folder <small>inside this vault; created if it does not exist</small></span>
          <input data-testid="okf-bundle-folder" list="okf-bundle-folders" bind:value={form.folder} required />
          <datalist id="okf-bundle-folders">
            {#each folders as folder (folder)}<option value={folder}></option>{/each}
          </datalist>
        </label>
        <label>
          <span>Title</span>
          <input data-testid="okf-bundle-title" placeholder="Team knowledge" bind:value={form.title} required />
        </label>
        <label>
          <span>Description <small>one sentence: what is in it and when to use it</small></span>
          <input data-testid="okf-bundle-description" bind:value={form.description} required />
        </label>
        <label>
          <span>License <small>an SPDX id such as CC-BY-4.0, only if you know it</small></span>
          <input data-testid="okf-bundle-license" bind:value={form.license} />
        </label>
        <div class="row">
          <button
            type="submit"
            class="primary"
            data-testid="okf-bundle-create-confirm"
            disabled={busy !== null || !form.folder.trim() || !form.title.trim() || !form.description.trim()}>Create bundle</button>
          {#if bundles.length > 0}<button type="button" onclick={() => (creating = false)}>Cancel</button>{/if}
        </div>
      </form>
    {:else}
      <div class="row">
        <button type="button" data-testid="okf-bundle-new" onclick={() => (creating = true)}>New bundle…</button>
      </div>
    {/if}
  {/if}

  {#if said}<p class="quiet" role="status" data-testid="okf-bundle-said">{said}</p>{/if}
  {#if error}<p class="error" data-testid="okf-bundle-error">{error}</p>{/if}
</div>

<style>
  .scrim {
    position: fixed;
    inset: 0;
    background: color-mix(in srgb, #000 22%, transparent);
    z-index: 40;
  }
  .sheet {
    position: fixed;
    inset: 8vh auto auto 50%;
    transform: translateX(-50%);
    width: min(46rem, 96vw);
    max-height: 84vh;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 14px 18px 16px;
    z-index: 41;
    outline: none;
  }
  header,
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  header {
    justify-content: space-between;
  }
  h2 {
    margin: 0;
    font-size: 1rem;
  }
  h3 {
    margin: 0;
    font-size: 0.9rem;
  }
  p {
    margin: 0;
    line-height: 1.5;
  }
  .grow {
    flex: 1;
  }
  .quiet {
    color: var(--muted);
    font-size: 12.5px;
  }
  .error {
    color: #b0552b;
  }
  .bundle {
    display: grid;
    gap: 6px;
    padding: 10px 12px;
    border: 1px solid var(--line);
    border-radius: 8px;
  }
  .summary {
    font-size: 12.5px;
    color: #b0552b;
  }
  .summary[data-ok='true'] {
    color: #2f8f5b;
  }
  .findings {
    margin: 0;
    padding: 0;
    list-style: none;
    display: grid;
    gap: 3px;
    max-height: 16rem;
    overflow: auto;
    font-size: 12.5px;
  }
  .findings li {
    display: flex;
    gap: 6px;
    align-items: baseline;
  }
  .findings li[data-level='info'] {
    color: var(--muted);
  }
  .code {
    font-family: ui-monospace, SFMono-Regular, Consolas, monospace;
    font-size: 11.5px;
    color: var(--muted);
  }
  li[data-level='error'] .code {
    color: #b0552b;
  }
  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--accent);
    font: inherit;
    cursor: pointer;
  }
  .create {
    display: grid;
    gap: 8px;
    padding: 10px 12px;
    border: 1px dashed var(--line-strong);
    border-radius: 8px;
  }
  label {
    display: grid;
    gap: 2px;
    font-size: 12.5px;
  }
  label span {
    color: var(--muted);
  }
  small {
    color: var(--faint);
  }
  input {
    height: 1.9rem;
    padding: 0 0.5rem;
    border: 1px solid var(--line-strong);
    border-radius: 5px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
  }
  @media (prefers-color-scheme: dark) {
    .error,
    .summary {
      color: #e08a5c;
    }
  }
</style>
