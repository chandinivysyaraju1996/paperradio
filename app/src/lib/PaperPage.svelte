<script lang="ts">
  import { onMount } from "svelte";
  import { api, errorText } from "./api";
  import BriefingPanel from "./BriefingPanel.svelte";
  import { briefing, progressText, writeBriefing } from "./briefing.svelte";
  import Dial from "./Dial.svelte";
  import ExportPanel from "./ExportPanel.svelte";
  import NoteControls from "./NoteControls.svelte";
  import NotesPanel from "./NotesPanel.svelte";
  import Reader from "./Reader.svelte";
  import { begin, cancel, end, flash, setNoteHandler } from "./dictation.svelte";
  import { formatMinutes, formatSpeed, kindName, minutesForChars, minutesLeft, SPEEDS } from "./format";
  import {
    chapterOf, chapterStarts, clampIndex, nextChapterTarget, previousChapterTarget, sentenceCount,
  } from "./nav";
  import { player, prefs, updateSettings } from "./stores.svelte";
  import type { Mode, NoteView, PaperView, SectionKind } from "./types";

  let { id, onback }: { id: string; onback: () => void } = $props();

  let view = $state<PaperView | null>(null);
  let error = $state("");
  let notes = $state<NoteView[]>([]);
  let tab = $state<"chapters" | "notes">("chapters");

  const script = $derived(view?.script);
  const starts = $derived(script ? chapterStarts(script) : []);
  const total = $derived(script ? sentenceCount(script) : 0);
  const tag = $derived(view ? `${id}|${view.mode_key}` : "");
  // The player's status, when it's this paper (in this mode) that's loaded.
  const mine = $derived(player.status && player.status.tag === tag ? player.status : null);
  const index = $derived(clampIndex(mine ? mine.index : (view?.position ?? 0), total));
  const playing = $derived(mine?.playing ?? false);
  const chapter = $derived(chapterOf(starts, index));
  const speed = $derived(prefs.settings?.speed ?? 1);
  const titles = $derived(script ? script.chapters.map((c, i) => (i === 0 ? "Title" : c.title)) : []);
  const left = $derived(script ? minutesLeft(script, index, speed) : 0);
  const acronyms = $derived(script ? Object.entries(script.acronyms) : []);
  const noted = $derived(new Set(notes.flatMap((n) => (n.at === null ? [] : [n.at]))));
  /** Summary mode, but the paper's briefing hasn't been written yet. */
  const needsBriefing = $derived(view?.mode.kind === "summary" && !view.briefing);
  const rewriting = $derived(!needsBriefing && briefing.writing === id);
  const bookmarkHere = $derived(notes.find((n) => n.at === index && n.kind === "bookmark" && !n.text));

  async function refreshNotes() {
    if (!view) return;
    try {
      notes = await api.listNotes(id, view.mode);
    } catch (e) {
      player.error = errorText(e);
    }
  }

  /** Bookmarks the sentence being read; again removes a plain bookmark. */
  function bookmark() {
    if (!view || needsBriefing) return;
    act(async () => {
      if (bookmarkHere) {
        await api.deleteNote(id, bookmarkHere.id);
        notes = notes.filter((n) => n.id !== bookmarkHere.id);
        flash("Bookmark removed");
      } else {
        await api.addBookmark(id, view!.mode, index);
        await refreshNotes();
        flash("Bookmarked");
      }
    });
  }

  function dictate() {
    if (view && !needsBriefing) begin(id, view.mode, index, playing);
  }

  /** Writes a new briefing in place of the saved one, then reloads it. */
  async function rewrite() {
    if (await writeBriefing(id)) load({ kind: "summary" });
    else if (briefing.error) player.error = briefing.error;
  }

  function chapterMinutes(c: number): number {
    const chars = script!.chapters[c].sentences.reduce((n, s) => n + s.text.length, 0);
    return minutesForChars(chars, speed);
  }

  async function act(f: () => Promise<unknown>) {
    try {
      await f();
    } catch (e) {
      player.error = errorText(e);
    }
  }

  /** Loads the paper in `mode` (or the last one used) and readies the voice. */
  async function load(mode?: Mode) {
    const keepPlaying = playing;
    try {
      view = await api.openPaper(id, mode);
      error = "";
    } catch (e) {
      error = errorText(e);
      return;
    }
    await refreshNotes();
    if (view.mode.kind === "summary" && !view.briefing) return;
    // Don't interrupt another paper that's playing; this one loads on Play.
    const other = player.status?.playing && player.status.tag !== null && !player.status.tag.startsWith(id);
    if (!other) await act(() => api.play(id, view!.mode, view!.position, keepPlaying));
  }

  function toggle() {
    if (!view || needsBriefing) return;
    act(() => (mine ? api.control("toggle") : api.play(id, view!.mode, index, true)));
  }

  /** Jumps to a sentence. `play` starts playback if it was paused. */
  function seekTo(i: number, play: boolean) {
    if (!view) return;
    const target = clampIndex(i, total);
    act(async () => {
      if (!mine) return api.play(id, view!.mode, target, play);
      await api.seek(target);
      if (play && !mine.playing) await api.control("play");
    });
  }

  const prevChapter = () => seekTo(previousChapterTarget(starts, index), false);
  function nextChapter() {
    const n = nextChapterTarget(starts, index, total);
    if (n !== null) seekTo(n, false);
  }

  function setMode(kind: Mode["kind"]) {
    if (!view || view.mode.kind === kind) return;
    if (kind === "sections") {
      const pick = view.kinds.filter((k) => k === "methods" || k === "results");
      load({ kind, sections: pick.length ? pick : view.kinds.slice(0, 1) });
    } else {
      load({ kind });
    }
  }

  function toggleKind(k: SectionKind) {
    if (view?.mode.kind !== "sections") return;
    const has = view.mode.sections.includes(k);
    const next = has ? view.mode.sections.filter((x) => x !== k) : [...view.mode.sections, k];
    if (next.length === 0) return;
    // Keep the paper's order.
    load({ kind: "sections", sections: view.kinds.filter((x) => next.includes(x)) });
  }

  function keys(e: KeyboardEvent) {
    const t = e.target as HTMLElement;
    if (t.closest("input, select, textarea, dialog, [role=dialog]")) return;
    if (e.metaKey || e.ctrlKey) return;
    if (e.key === "Escape") {
      cancel();
    } else if ((e.key === "b" || e.key === "B") && !e.repeat) {
      e.preventDefault();
      bookmark();
    } else if ((e.key === "d" || e.key === "D") && !e.repeat) {
      e.preventDefault();
      dictate();
    } else if (e.key === " ") {
      e.preventDefault();
      toggle();
    } else if (e.key === "ArrowRight") {
      e.preventDefault();
      if (e.altKey || e.shiftKey) nextChapter();
      else seekTo(index + 1, false);
    } else if (e.key === "ArrowLeft") {
      e.preventDefault();
      if (e.altKey || e.shiftKey) prevChapter();
      else seekTo(index - 1, false);
    }
  }

  const readout = $derived.by(() => {
    if (player.error) return player.error;
    if (mine?.finished) return "Finished";
    if (mine?.buffering) return "Getting the voice ready";
    return `${formatMinutes(left)} left`;
  });

  function keysUp(e: KeyboardEvent) {
    if (e.key === "d" || e.key === "D") end();
  }

  onMount(() => {
    load();
    setNoteHandler(() => {
      refreshNotes();
    });
    return () => {
      cancel();
      setNoteHandler(null);
    };
  });
</script>

<svelte:window onkeydown={keys} onkeyup={keysUp} onblur={() => end()} />

{#if error}
  <div class="failed">
    <button class="quiet" onclick={onback}>Back to the library</button>
    <p class="error" role="alert">This paper couldn't be opened: {error}</p>
  </div>
{:else if view && script}
  <div class="page">
    <aside>
      <button class="quiet back" onclick={onback}>
        <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true"><path d="M10 3 5 8l5 5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" /></svg>
        Library
      </button>

      <div class="modes" role="radiogroup" aria-label="What to read">
        {#each [["full", "Whole paper"], ["summary", "Summary"], ["skim", "Skim"], ["sections", "Pick sections"]] as [kind, label]}
          <button
            role="radio"
            aria-checked={view.mode.kind === kind}
            class:on={view.mode.kind === kind}
            onclick={() => setMode(kind as Mode["kind"])}>{label}</button>
        {/each}
      </div>
      {#if view.mode.kind === "skim"}
        <p class="hint">A first look: the abstract, the end of the introduction, the figure captions and the conclusion.</p>
      {:else if view.mode.kind === "summary"}
        <p class="hint">
          An AI briefing of the whole paper: overview, main ideas and takeaways.
          {#if view.briefing}
            Written on this Mac by {view.briefing.model}{view.briefing.condensed ? " from a shortened copy of this long paper" : ""}.
            It can get details wrong, so check numbers against the paper.
          {/if}
        </p>
        {#if rewriting}
          <p class="hint" aria-live="polite">Writing a new one: {progressText(briefing.progress).toLowerCase()}…</p>
        {:else if view.briefing}
          <button class="quiet again" disabled={briefing.writing !== null} onclick={rewrite}>Write it again</button>
        {/if}
      {:else if view.mode.kind === "full"}
        <p class="hint">The paper itself. Leaves out the title page, contents, references, acknowledgements, funding and other statements, and appendices.</p>
      {:else}
        <fieldset class="kinds">
          <legend class="visually-hidden">Sections to read</legend>
          {#each view.kinds as k}
            <label>
              <input
                type="checkbox"
                checked={view.mode.sections.includes(k)}
                onchange={() => toggleKind(k)} />
              {kindName(k)}
            </label>
          {/each}
        </fieldset>
      {/if}
      {#if view.scanned_pages > 0}
        <p class="hint">
          Scanned paper: its text was read from the page images on this Mac, so expect the odd
          misread word.
        </p>
      {/if}

      <div class="tabs" role="tablist" aria-label="Sidebar">
        <button role="tab" aria-selected={tab === "chapters"} class:on={tab === "chapters"} onclick={() => (tab = "chapters")}>Chapters</button>
        <button role="tab" aria-selected={tab === "notes"} class:on={tab === "notes"} onclick={() => (tab = "notes")}>
          Notes{#if notes.length}<span class="count">{notes.length}</span>{/if}
        </button>
      </div>

      {#if tab === "notes"}
        <NotesPanel paperId={id} title={view.meta.title} bind:notes current={index} onjump={(i) => seekTo(i, true)} />
      {:else}
      <nav aria-label="Chapters">
        <ol>
          {#each script.chapters as ch, c}
            <li>
              <button
                class:current={c === chapter}
                aria-current={c === chapter ? "true" : undefined}
                disabled={!ch.sentences.length}
                onclick={() => seekTo(starts[c], true)}>
                <span class="ch-title">{c === 0 ? "Title" : ch.title}</span>
                <span class="ch-min">{Math.max(1, Math.round(chapterMinutes(c)))} min</span>
              </button>
            </li>
          {/each}
        </ol>
      </nav>
      {/if}

      {#if acronyms.length}
        <details class="acronyms">
          <summary>Acronyms it learned ({acronyms.length})</summary>
          <dl>
            {#each acronyms as [short, long]}
              <dt>{short}</dt>
              <dd>{long}</dd>
            {/each}
          </dl>
        </details>
      {/if}

      <button class="quiet pdf" onclick={() => act(() => api.openPdf(id))}>Open the original PDF</button>
    </aside>

    <div class="reading">
      {#if needsBriefing}
        <BriefingPanel {id} onwritten={() => load({ kind: "summary" })} />
      {:else}
        <Reader {script} {index} {noted} onpick={(i) => seekTo(i, true)} />
      {/if}
    </div>

    <footer class="bar" class:idle={needsBriefing}>
      <div class="transport">
        <button class="icon" onclick={prevChapter} aria-label="Previous chapter" title="Previous chapter (Shift ←)">
          <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M5 4v12M16 4l-8 6 8 6z" /></svg>
        </button>
        <button class="icon" onclick={() => seekTo(index - 1, false)} aria-label="Previous sentence" title="Previous sentence (←)">
          <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M13 5l-6 5 6 5" class="line" /></svg>
        </button>
        <button class="play" onclick={toggle} aria-label={playing ? "Pause" : "Play"} title="Play or pause (Space)">
          {#if playing}
            <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M6 4h3v12H6zM11 4h3v12h-3z" /></svg>
          {:else}
            <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M6 3.5v13l11-6.5z" /></svg>
          {/if}
        </button>
        <button class="icon" onclick={() => seekTo(index + 1, false)} aria-label="Next sentence" title="Next sentence (→)">
          <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M7 5l6 5-6 5" class="line" /></svg>
        </button>
        <button class="icon" onclick={nextChapter} aria-label="Next chapter" title="Next chapter (Shift →)">
          <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M15 4v12M4 4l8 6-8 6z" /></svg>
        </button>
      </div>

      <div class="tuner">
        <Dial {total} {starts} {titles} {index} onseek={(i) => seekTo(i, false)} />
        <div class="readout">
          <span class="now-chapter">{titles[chapter]}</span>
          <span class:error={!!player.error} class:waiting={mine?.buffering} aria-live="polite">{readout}</span>
        </div>
      </div>

      <div class="extras">
        <NoteControls onbookmark={bookmark} onstart={dictate} bookmarked={!!bookmarkHere} />
        <label class="speed">
          <span class="visually-hidden">Speed</span>
          <select
            value={speed}
            onchange={(e) => updateSettings({ speed: Number((e.target as HTMLSelectElement).value) })}>
            {#each SPEEDS as s}
              <option value={s}>{formatSpeed(s)}</option>
            {/each}
          </select>
        </label>
        {#if !needsBriefing}<ExportPanel paperId={id} title={view.meta.title} mode={view.mode} minutes={minutesLeft(script, 0, speed)} />{/if}
      </div>
    </footer>
  </div>
{/if}

<style>
  .page {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: 264px 1fr;
    grid-template-rows: 1fr var(--bar);
  }

  aside {
    grid-row: 1;
    overflow-y: auto;
    border-right: 1px solid var(--rule);
    padding: 14px 14px 24px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .back {
    align-self: flex-start;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    margin-left: -6px;
  }

  .modes {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 2px;
    background: var(--rule);
    border-radius: 8px;
    padding: 2px;
    font-size: var(--t-small);
  }

  .modes button {
    white-space: nowrap;
    padding: 5px 6px;
    border-radius: 6px;
    color: var(--ink-2);
  }

  .modes button.on {
    background: var(--sheet);
    color: var(--ink);
    font-weight: 600;
    box-shadow: 0 1px 2px color-mix(in srgb, var(--ink) 15%, transparent);
  }

  .hint {
    margin: -2px 2px 0;
    font-size: var(--t-small);
    color: var(--ink-3);
  }

  .again {
    align-self: flex-start;
    margin: -6px 0 0 -6px;
    font-size: var(--t-small);
  }

  /* Nothing to play until the briefing is written. */
  .bar.idle .transport,
  .bar.idle .tuner,
  .bar.idle .extras {
    opacity: 0.4;
    pointer-events: none;
  }

  .kinds {
    border: 0;
    margin: 0;
    padding: 0 2px;
    display: grid;
    gap: 3px;
  }

  .kinds label {
    display: flex;
    gap: 7px;
    align-items: center;
  }

  .tabs {
    display: flex;
    gap: 14px;
    border-bottom: 1px solid var(--rule);
    margin-top: 2px;
  }

  .tabs button {
    padding: 4px 0 7px;
    margin-bottom: -1px;
    color: var(--ink-3);
    border-bottom: 2px solid transparent;
    font-weight: 600;
    font-size: var(--t-small);
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .tabs button.on {
    color: var(--ink);
    border-bottom-color: var(--ink);
  }

  .count {
    min-width: 16px;
    padding: 0 4px;
    border-radius: 8px;
    background: var(--signal-soft);
    color: var(--signal);
    font-size: 11px;
    text-align: center;
  }

  nav ol {
    list-style: none;
    margin: 4px 0 0;
    padding: 0;
  }

  nav button {
    width: 100%;
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 10px;
    text-align: left;
    padding: 6px 8px 6px 12px;
    border-radius: 6px;
    position: relative;
  }

  nav button:hover:not(:disabled) {
    background: var(--rule);
  }

  nav button.current {
    font-weight: 600;
  }

  /* The chapter being read is marked with the same highlighter as the text. */
  nav button.current::before {
    content: "";
    position: absolute;
    left: 2px;
    top: 7px;
    bottom: 7px;
    width: 4px;
    border-radius: 2px;
    background: var(--hi);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--ink) 15%, transparent);
  }

  .ch-title {
    overflow: hidden;
    text-overflow: ellipsis;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
  }

  .ch-min {
    flex: none;
    color: var(--ink-3);
    font-size: var(--t-small);
    font-variant-numeric: tabular-nums;
    font-weight: 400;
  }

  .acronyms {
    font-size: var(--t-small);
    color: var(--ink-2);
    padding: 0 4px;
  }

  .acronyms summary {
    cursor: pointer;
  }

  .acronyms dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 3px 10px;
    margin: 8px 0 0;
  }

  .acronyms dt {
    font-weight: 600;
    color: var(--ink);
  }

  .acronyms dd {
    margin: 0;
  }

  .pdf {
    align-self: flex-start;
    margin-top: auto;
    font-size: var(--t-small);
  }

  .reading {
    grid-row: 1;
    position: relative;
    min-height: 0;
    background: var(--sheet);
  }

  .bar {
    grid-column: 1 / -1;
    grid-row: 2;
    display: grid;
    grid-template-columns: auto 1fr auto;
    align-items: center;
    gap: 22px;
    padding: 0 20px;
    border-top: 1px solid var(--rule-strong);
    background: var(--paper);
  }

  .transport {
    display: flex;
    align-items: center;
    gap: 2px;
  }

  .transport svg {
    width: 18px;
    height: 18px;
    fill: currentColor;
  }

  .transport svg .line {
    fill: none;
    stroke: currentColor;
    stroke-width: 2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .icon {
    width: 34px;
    height: 34px;
    display: grid;
    place-items: center;
    border-radius: 50%;
    color: var(--ink-2);
  }

  .icon:hover {
    background: var(--rule);
    color: var(--ink);
  }

  .play {
    width: 48px;
    height: 48px;
    margin: 0 6px;
    display: grid;
    place-items: center;
    border-radius: 50%;
    background: var(--ink);
    color: var(--paper);
  }

  .play svg {
    width: 20px;
    height: 20px;
  }

  .play:hover {
    background: var(--signal);
    color: var(--signal-ink);
  }

  .tuner {
    min-width: 0;
    display: grid;
    gap: 6px;
    padding-top: 6px;
  }

  .readout {
    display: flex;
    justify-content: space-between;
    gap: 16px;
    font-size: var(--t-small);
    color: var(--ink-2);
    font-variant-numeric: tabular-nums;
  }

  .now-chapter {
    font-family: var(--serif);
    font-size: 14px;
    color: var(--ink);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .readout .error {
    color: var(--danger);
  }

  .waiting {
    animation: pulse 1.4s ease-in-out infinite;
  }

  @keyframes pulse {
    50% {
      opacity: 0.45;
    }
  }

  .extras {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .speed select {
    font-variant-numeric: tabular-nums;
  }

  .failed {
    padding: 40px 48px;
  }

  @media (max-width: 980px) {
    .page {
      grid-template-columns: 220px 1fr;
    }
    .bar {
      gap: 14px;
    }
  }
</style>
