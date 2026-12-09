<script lang="ts">
  // Bookmark and dictate buttons for the player bar. Hold the microphone to
  // talk (a quick tap starts, a second tap stops); the first use offers the
  // one-time model download.
  import { begin, cancel, dictation, dismissSetup, downloadModel, end, MAX_SECONDS } from "./dictation.svelte";
  import { formatSize } from "./format";

  let {
    onbookmark,
    onstart,
    bookmarked,
  }: { onbookmark: () => void; onstart: () => void; bookmarked: boolean } = $props();

  let pressedAt = 0;
  let tapMode = false;

  const recording = $derived(dictation.phase === "recording" || dictation.phase === "starting");
  const percent = $derived(dictation.total ? Math.round((dictation.done / dictation.total) * 100) : 0);
  const remaining = $derived(Math.max(0, Math.ceil(MAX_SECONDS - dictation.seconds)));

  function down(e: PointerEvent) {
    if (e.button !== 0) return;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    if (recording && tapMode) {
      tapMode = false;
      end();
      return;
    }
    pressedAt = Date.now();
    onstart();
  }

  function up() {
    if (!recording || tapMode) return;
    // A short tap keeps recording until the next tap.
    if (Date.now() - pressedAt < 350) tapMode = true;
    else end();
  }

  function seconds(s: number) {
    const m = Math.floor(s / 60);
    return `${m}:${String(Math.floor(s % 60)).padStart(2, "0")}`;
  }
</script>

<div class="notes-controls">
  <button
    class="icon"
    class:on={bookmarked}
    onclick={onbookmark}
    aria-label="Bookmark this sentence"
    title="Bookmark this sentence (B)">
    <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M6 3h8v14l-4-3-4 3z" /></svg>
  </button>

  <button
    class="mic"
    class:live={recording}
    class:busy={dictation.phase === "transcribing"}
    style:--level={dictation.level}
    onpointerdown={down}
    onpointerup={up}
    onkeydown={(e) => {
      if ((e.key === "Enter" || e.key === " ") && !e.repeat) {
        e.preventDefault();
        e.stopPropagation();
        if (recording) end();
        else onstart();
      }
    }}
    aria-label={recording ? "Stop and save the note" : "Dictate a note"}
    aria-pressed={recording}
    title="Hold to dictate a note (hold D)">
    <svg viewBox="0 0 20 20" aria-hidden="true">
      <rect x="7" y="2.5" width="6" height="10" rx="3" />
      <path d="M4.5 9.5a5.5 5.5 0 0 0 11 0M10 15v2.5" class="line" />
    </svg>
  </button>

  {#if recording}
    <div class="status live" role="status">
      <span class="dot"></span>
      Listening {seconds(dictation.seconds)}
      {#if remaining <= 15}<span class="muted">· {remaining} s left</span>{/if}
      <button class="quiet" onclick={cancel}>Discard</button>
    </div>
  {:else if dictation.phase === "transcribing"}
    <div class="status" role="status">Writing it down…</div>
  {:else if dictation.message}
    <div class="status" role="status">{dictation.message}</div>
  {:else if dictation.error && dictation.phase === "idle"}
    <div class="status error" role="alert">{dictation.error}</div>
  {/if}

  {#if dictation.phase === "needs-model" || dictation.phase === "downloading"}
    <div class="panel" role="dialog" aria-label="Set up dictation">
      {#if dictation.phase === "downloading"}
        <p>Downloading the dictation model. You can keep listening meanwhile.</p>
        <div class="track"><span style:width="{percent}%"></span></div>
        <p class="muted">{formatSize(dictation.done)} of {formatSize(dictation.total)}</p>
      {:else}
        <p>
          Dictated notes are turned into text on this Mac, never sent anywhere. That needs a
          one-time download of the speech model ({formatSize(dictation.total)}).
        </p>
        {#if dictation.error}<p class="error">{dictation.error}</p>{/if}
        <div class="row">
          <button class="quiet" onclick={dismissSetup}>Not now</button>
          <button class="primary" onclick={downloadModel}>Download</button>
        </div>
      {/if}
    </div>
  {/if}
</div>

<style>
  .notes-controls {
    position: relative;
    display: flex;
    align-items: center;
    gap: 2px;
  }

  svg {
    width: 18px;
    height: 18px;
    fill: currentColor;
  }

  svg .line {
    fill: none;
    stroke: currentColor;
    stroke-width: 1.7;
    stroke-linecap: round;
  }

  .icon,
  .mic {
    width: 34px;
    height: 34px;
    display: grid;
    place-items: center;
    border-radius: 50%;
    color: var(--ink-2);
  }

  .icon:hover,
  .mic:hover {
    background: var(--rule);
    color: var(--ink);
  }

  .icon.on {
    color: var(--signal);
  }

  /* While recording the button glows with the voice's loudness. */
  .mic.live {
    background: var(--danger);
    color: #fff;
    box-shadow: 0 0 0 calc(3px + var(--level, 0) * 10px)
      color-mix(in srgb, var(--danger) 25%, transparent);
    transition: box-shadow 0.08s linear;
  }

  .mic.busy {
    animation: pulse 1.2s ease-in-out infinite;
  }

  @keyframes pulse {
    50% {
      opacity: 0.4;
    }
  }

  .status {
    position: absolute;
    bottom: calc(100% + 10px);
    right: 0;
    white-space: nowrap;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 12px;
    border-radius: 999px;
    background: var(--ink);
    color: var(--paper);
    font-size: var(--t-small);
    box-shadow: 0 4px 14px color-mix(in srgb, var(--ink) 25%, transparent);
    font-variant-numeric: tabular-nums;
  }

  .status.error {
    background: var(--danger);
    color: #fff;
    white-space: normal;
    width: max-content;
    max-width: 320px;
  }

  .status .quiet {
    color: var(--paper);
    text-decoration: underline;
    padding: 0 2px;
  }

  .status .muted {
    opacity: 0.7;
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--danger);
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--danger) 35%, transparent);
  }

  .panel {
    position: absolute;
    bottom: calc(100% + 12px);
    right: -8px;
    width: 300px;
    padding: 14px 16px;
    border-radius: 10px;
    background: var(--sheet);
    border: 1px solid var(--rule-strong);
    box-shadow: 0 10px 30px color-mix(in srgb, var(--ink) 18%, transparent);
    font-size: var(--t-small);
    display: grid;
    gap: 10px;
    z-index: 5;
  }

  .panel p {
    margin: 0;
  }

  .muted {
    color: var(--ink-3);
  }

  .error {
    color: var(--danger);
  }

  .row {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }

  .track {
    height: 6px;
    border-radius: 3px;
    background: var(--rule);
    overflow: hidden;
  }

  .track span {
    display: block;
    height: 100%;
    background: var(--signal);
    transition: width 0.3s;
  }
</style>
