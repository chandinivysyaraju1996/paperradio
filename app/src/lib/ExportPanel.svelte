<script lang="ts">
  import { api, errorText } from "./api";
  import { formatMinutes, modeName } from "./format";
  import { exporting } from "./stores.svelte";
  import type { Mode } from "./types";

  let {
    paperId,
    title,
    mode,
    minutes,
  }: { paperId: string; title: string; mode: Mode; minutes: number } = $props();

  let open = $state(false);
  const mine = $derived(exporting.paperId === paperId);
  const running = $derived(mine && exporting.running);
  const percent = $derived(
    exporting.total ? Math.round((exporting.done / exporting.total) * 100) : 0,
  );

  function safeName(t: string): string {
    const base = t.replace(/[\\/:*?"<>|]+/g, " ").replace(/\s+/g, " ").trim().slice(0, 80);
    return `${base || "paper"}${mode.kind === "skim" || mode.kind === "summary" ? ` (${mode.kind})` : ""}.m4a`;
  }

  async function start() {
    const path = await api.pickSavePath(safeName(title));
    if (!path) return;
    Object.assign(exporting, {
      paperId,
      running: true,
      done: 0,
      total: 0,
      report: null,
      error: "",
    });
    try {
      await api.exportAudio(paperId, mode, path);
    } catch (e) {
      exporting.running = false;
      exporting.error = errorText(e);
    }
  }
</script>

<div class="export">
  <button class="quiet" onclick={() => (open = !open)} aria-expanded={open}>
    {running ? `Saving audio ${percent}%` : "Save as audio"}
  </button>

  {#if open}
    <div class="panel" role="dialog" aria-label="Save as audio">
      {#if running}
        <p>Saving {modeName(mode).toLowerCase()} as audio. You can keep listening meanwhile.</p>
        <div class="track"><span style:width="{percent}%"></span></div>
        <p class="muted">{exporting.done} of {exporting.total || "…"} sentences</p>
        <button class="quiet" onclick={() => api.cancelExport()}>Stop saving</button>
      {:else if mine && exporting.report}
        <p>Saved {formatMinutes(exporting.report.seconds / 60)} of audio, with a chapter list beside it.</p>
        {#if exporting.report.skipped.length}
          <p class="muted">{exporting.report.skipped.length} sentences couldn't be read and were left out.</p>
        {/if}
        <button class="primary" onclick={() => api.reveal(exporting.report!.output)}>Show in Finder</button>
      {:else}
        <p>
          Save {modeName(mode).toLowerCase()} as an M4A file for any podcast app. It runs about
          {formatMinutes(minutes)}, and takes a little less than that to make.
        </p>
        {#if mine && exporting.error}
          <p class="error">{exporting.error}</p>
        {/if}
        <button class="primary" onclick={start}>Choose where to save</button>
      {/if}
    </div>
  {/if}
</div>

<style>
  .export {
    position: relative;
  }

  .export > .quiet {
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .panel {
    position: absolute;
    right: 0;
    bottom: calc(100% + 12px);
    width: 300px;
    background: var(--sheet);
    border: 1px solid var(--rule-strong);
    border-radius: 10px;
    padding: 14px 16px 16px;
    box-shadow: 0 10px 30px color-mix(in srgb, var(--ink) 18%, transparent);
    z-index: 5;
  }

  .panel p {
    margin: 0 0 10px;
  }

  .track {
    height: 4px;
    background: var(--rule);
    border-radius: 2px;
    overflow: hidden;
    margin-bottom: 6px;
  }

  .track span {
    display: block;
    height: 100%;
    background: var(--signal);
  }
</style>
