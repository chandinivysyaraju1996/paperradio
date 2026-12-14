<script lang="ts">
  import { onMount } from "svelte";
  import { api, errorText } from "./api";
  import { formatDay } from "./format";
  import type { ImportProgress, LibraryEntry } from "./types";

  let { onopen }: { onopen: (id: string) => void } = $props();

  let entries = $state<LibraryEntry[] | null>(null);
  let reading = $state<string[]>([]);
  /** Set while a scanned PDF's pages are being read. */
  let scanning = $state<ImportProgress | null>(null);
  let problems = $state<{ file: string; error: string }[]>([]);
  let dragging = $state(false);
  let error = $state("");

  async function refresh() {
    try {
      entries = await api.listPapers();
    } catch (e) {
      error = errorText(e);
    }
  }

  const fileName = (p: string) => p.split(/[\\/]/).pop() ?? p;

  async function add(paths: string[]) {
    const pdfs = paths.filter((p) => p.toLowerCase().endsWith(".pdf"));
    problems = paths
      .filter((p) => !pdfs.includes(p))
      .map((p) => ({ file: fileName(p), error: "only PDF files can be added" }));
    if (!pdfs.length) return;
    reading = pdfs.map(fileName);
    try {
      const result = await api.importPdfs(pdfs);
      problems = [...problems, ...result.failed];
    } catch (e) {
      problems = [...problems, { file: reading.join(", "), error: errorText(e) }];
    } finally {
      reading = [];
      scanning = null;
      await refresh();
    }
  }

  async function choose() {
    const paths = await api.pickPdfs();
    if (paths.length) await add(paths);
  }

  async function remove(e: LibraryEntry) {
    const ok = await api.confirm(
      `Remove "${e.title}" from your library? Its saved position goes too. The original PDF file isn't touched.`,
      "Remove",
    );
    if (!ok) return;
    try {
      await api.deletePaper(e.id);
      await refresh();
    } catch (err) {
      error = errorText(err);
    }
  }

  function listened(p: number): string {
    if (p <= 0) return "Not started";
    if (p >= 0.995) return "Finished";
    return `${Math.round(p * 100)}% listened`;
  }

  onMount(() => {
    refresh();
    const stop = api.onFileDrop(add, (over) => (dragging = over));
    const stopProgress = api.listen<ImportProgress>("import-progress", (p) => {
      scanning = p.done < p.total ? p : null;
    });
    return () => {
      stop.then((f) => f());
      stopProgress.then((f) => f());
    };
  });
</script>

<section class="library">
  <header>
    <h1>Library</h1>
    <button class="primary" onclick={choose} disabled={reading.length > 0}>Add PDFs</button>
  </header>

  {#if scanning}
    <p class="status" role="status">
      {scanning.file} is a scanned paper. Reading its text from the page images: page
      {scanning.done + 1} of {scanning.total}…
    </p>
  {:else if reading.length}
    <p class="status" role="status">
      Finding the sections in {reading.join(", ")}…
    </p>
  {/if}

  {#if problems.length}
    <div class="problems" role="alert">
      {#each problems as p}
        <p><strong>{p.file}</strong> wasn't added: {p.error}.</p>
      {/each}
      <button class="quiet" onclick={() => (problems = [])}>Dismiss</button>
    </div>
  {/if}

  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}

  {#if entries && entries.length === 0 && !reading.length}
    <div class="empty">
      <h2>Add a paper to start listening.</h2>
      <p>
        Drop PDF files anywhere in this window, or choose them from your computer. Papers stay on
        this computer.
      </p>
      <button class="primary" onclick={choose}>Choose PDFs</button>
    </div>
  {:else if entries}
    <ol class="papers">
      {#each entries as e (e.id)}
        <li>
          <button class="paper" onclick={() => onopen(e.id)}>
            <span class="title">{e.title}</span>
            <span class="meta">
              {e.file_name}, added {formatDay(e.added)}
            </span>
            <span class="listened">
              <span class="track" aria-hidden="true">
                <span style:width="{Math.min(e.progress, 1) * 100}%"></span>
              </span>
              {listened(e.progress)}
            </span>
          </button>
          <button class="quiet remove" onclick={() => remove(e)} aria-label="Remove {e.title}">
            Remove
          </button>
        </li>
      {/each}
    </ol>
  {/if}
</section>

{#if dragging}
  <div class="drop" aria-hidden="true">
    <p>Drop PDFs to add them</p>
  </div>
{/if}

<style>
  .library {
    flex: 1;
    overflow-y: auto;
    padding: 36px 48px 64px;
  }

  header {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    max-width: 860px;
    margin-bottom: 20px;
  }

  h1 {
    font-size: var(--t-h1);
  }

  .status {
    color: var(--ink-2);
    max-width: 860px;
  }

  .problems {
    max-width: 860px;
    border-left: 3px solid var(--danger);
    padding: 6px 14px;
    margin-bottom: 16px;
  }

  .problems p {
    margin: 4px 0;
  }

  .papers {
    list-style: none;
    padding: 0;
    margin: 0;
    max-width: 860px;
    border-top: 1px solid var(--rule);
  }

  li {
    display: flex;
    align-items: center;
    border-bottom: 1px solid var(--rule);
  }

  .paper {
    flex: 1;
    min-width: 0;
    text-align: left;
    display: grid;
    gap: 3px;
    padding: 16px 12px 14px 0;
  }

  .title {
    font-family: var(--serif);
    font-size: 20px;
    line-height: 1.3;
    font-weight: 500;
  }

  .paper:hover .title {
    color: var(--signal);
  }

  .meta {
    color: var(--ink-3);
    font-size: var(--t-small);
  }

  .listened {
    display: flex;
    align-items: center;
    gap: 10px;
    color: var(--ink-2);
    font-size: var(--t-small);
    margin-top: 4px;
  }

  .track {
    width: 120px;
    height: 4px;
    border-radius: 2px;
    background: var(--rule);
    overflow: hidden;
  }

  .track span {
    display: block;
    height: 100%;
    background: var(--hi);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--ink) 12%, transparent);
  }

  .remove {
    opacity: 0;
    font-size: var(--t-small);
  }

  li:hover .remove,
  .remove:focus-visible {
    opacity: 1;
  }

  .empty {
    max-width: 520px;
    padding: 56px 0;
  }

  .empty h2 {
    font-size: var(--t-h2);
    margin-bottom: 10px;
  }

  .empty p {
    font-family: var(--serif);
    font-size: 18px;
    line-height: 1.55;
    color: var(--ink-2);
    margin: 0 0 22px;
  }

  .drop {
    position: fixed;
    inset: var(--titlebar) 0 0 0;
    display: grid;
    place-items: center;
    background: color-mix(in srgb, var(--paper) 86%, transparent);
    border: 3px dashed var(--signal);
    pointer-events: none;
  }

  .drop p {
    font-family: var(--serif);
    font-size: 28px;
    background: var(--hi);
    color: var(--hi-ink);
    padding: 4px 14px;
  }
</style>
