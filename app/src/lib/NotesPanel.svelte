<script lang="ts">
  // The paper's notes in reading order. Click a quote to hear it again; click
  // the text to fix a transcription or annotate a bookmark.
  import { api, errorText } from "./api";
  import type { NoteView } from "./types";

  let {
    paperId,
    title,
    notes = $bindable(),
    current,
    onjump,
  }: {
    paperId: string;
    title: string;
    notes: NoteView[];
    current: number;
    onjump: (index: number) => void;
  } = $props();

  let editing = $state<number | null>(null);
  let draft = $state("");
  let error = $state("");
  let saved = $state("");

  function startEdit(n: NoteView) {
    editing = n.id;
    draft = n.text;
  }

  async function saveEdit(n: NoteView) {
    if (editing !== n.id) return;
    editing = null;
    if (draft.trim() === n.text) return;
    try {
      const updated = await api.editNote(paperId, n.id, draft);
      notes = notes.map((x) => (x.id === n.id ? { ...x, text: updated.text } : x));
    } catch (e) {
      error = errorText(e);
    }
  }

  async function remove(n: NoteView) {
    try {
      await api.deleteNote(paperId, n.id);
      notes = notes.filter((x) => x.id !== n.id);
    } catch (e) {
      error = errorText(e);
    }
  }

  async function exportMarkdown() {
    error = "";
    const base = title.replace(/[\\/:*?"<>|]+/g, " ").replace(/\s+/g, " ").trim().slice(0, 70);
    const path = await api.pickSavePath(`Notes - ${base || "paper"}.md`, "markdown");
    if (!path) return;
    try {
      const written = await api.exportNotes(paperId, path);
      saved = written;
    } catch (e) {
      error = errorText(e);
    }
  }

  async function copyMarkdown() {
    error = "";
    try {
      await navigator.clipboard.writeText(await api.notesMarkdown(paperId));
      saved = "copied";
      setTimeout(() => saved === "copied" && (saved = ""), 2500);
    } catch (e) {
      error = errorText(e);
    }
  }

  function focus(el: HTMLTextAreaElement) {
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
  }
</script>

<div class="notes">
  {#if notes.length === 0}
    <p class="empty">
      No notes yet. Press <kbd>B</kbd> to bookmark the sentence you're hearing, or hold
      <kbd>D</kbd> (or the microphone button) and say what you're thinking.
    </p>
  {:else}
    <ol>
      {#each notes as n (n.id)}
        <li class:here={n.at !== null && n.at === current}>
          <div class="where">
            <span class="chapter">{n.chapter}</span>
            <span class="page">p. {n.page + 1}</span>
          </div>
          <button
            class="quote"
            disabled={n.at === null}
            title={n.at === null ? "This listening mode leaves that part out" : "Play from here"}
            onclick={() => n.at !== null && onjump(n.at)}>{n.quote}</button>
          {#if editing === n.id}
            <textarea
              bind:value={draft}
              use:focus
              rows="3"
              aria-label="Note text"
              onblur={() => saveEdit(n)}
              onkeydown={(e) => {
                if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  saveEdit(n);
                } else if (e.key === "Escape") {
                  editing = null;
                }
              }}></textarea>
          {:else if n.text}
            <button class="text" onclick={() => startEdit(n)} title="Edit">{n.text}</button>
          {:else}
            <button class="text add" onclick={() => startEdit(n)}>Add a note</button>
          {/if}
          <button class="remove" onclick={() => remove(n)} aria-label="Delete this note" title="Delete">
            <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8" /></svg>
          </button>
        </li>
      {/each}
    </ol>
    <div class="export">
      <button class="quiet" onclick={exportMarkdown}>Save as Markdown</button>
      <button class="quiet" onclick={copyMarkdown}>{saved === "copied" ? "Copied" : "Copy"}</button>
    </div>
    {#if saved && saved !== "copied"}
      <p class="done">Saved. <button class="link" onclick={() => api.reveal(saved)}>Show in Finder</button></p>
    {/if}
  {/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
</div>

<style>
  .notes {
    display: grid;
    gap: 10px;
    font-size: var(--t-small);
  }

  .empty {
    margin: 4px 4px 0;
    color: var(--ink-3);
    line-height: 1.5;
  }

  kbd {
    font-family: var(--sans);
    font-size: 11px;
    border: 1px solid var(--rule-strong);
    border-bottom-width: 2px;
    border-radius: 4px;
    padding: 0 4px;
    color: var(--ink-2);
  }

  ol {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 6px;
  }

  li {
    position: relative;
    padding: 8px 26px 8px 10px;
    border-radius: 8px;
    border: 1px solid var(--rule);
    background: var(--sheet);
    display: grid;
    gap: 4px;
  }

  li.here {
    border-color: var(--hi);
    box-shadow: inset 3px 0 0 var(--hi);
  }

  .where {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    color: var(--ink-3);
    font-size: 11px;
  }

  .chapter {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .page {
    flex: none;
    font-variant-numeric: tabular-nums;
  }

  .quote {
    text-align: left;
    font-family: var(--serif);
    font-size: 13.5px;
    line-height: 1.4;
    color: var(--ink-2);
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
    padding: 0;
  }

  .quote:hover:not(:disabled) {
    color: var(--ink);
    text-decoration: underline dotted var(--ink-3);
  }

  .quote:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .text {
    text-align: left;
    color: var(--ink);
    line-height: 1.45;
    padding: 0;
    white-space: pre-wrap;
  }

  .text.add {
    color: var(--ink-3);
  }

  .text:hover {
    color: var(--signal);
  }

  textarea {
    font: inherit;
    width: 100%;
    resize: vertical;
    padding: 6px 8px;
    border: 1px solid var(--rule-strong);
    border-radius: 6px;
    background: var(--paper);
    color: var(--ink);
  }

  .remove {
    position: absolute;
    top: 6px;
    right: 4px;
    width: 20px;
    height: 20px;
    display: grid;
    place-items: center;
    border-radius: 50%;
    color: var(--ink-3);
    opacity: 0;
  }

  li:hover .remove,
  .remove:focus-visible {
    opacity: 1;
  }

  .remove:hover {
    background: var(--rule);
    color: var(--danger);
  }

  .remove svg {
    width: 10px;
    height: 10px;
    stroke: currentColor;
    stroke-width: 2;
    stroke-linecap: round;
  }

  .export {
    display: flex;
    gap: 4px;
  }

  .done {
    margin: 0 4px;
    color: var(--ink-2);
  }

  .link {
    color: var(--signal);
    text-decoration: underline;
    padding: 0;
  }

  .error {
    margin: 0 4px;
    color: var(--danger);
  }
</style>
