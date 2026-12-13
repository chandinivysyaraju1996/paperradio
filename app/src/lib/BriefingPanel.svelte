<script lang="ts">
  // Shown in Summary mode until the paper has a briefing: download the
  // model if needed, then write the briefing, with progress.
  import { onMount } from "svelte";
  import {
    briefing, cancelBriefing, checkBriefing, downloadBriefingModel, progressFraction, progressText,
    writeBriefing,
  } from "./briefing.svelte";
  import { formatSize } from "./format";

  let { id, onwritten }: { id: string; onwritten: () => void } = $props();

  const mine = $derived(briefing.writing === id);
  const busyElsewhere = $derived(briefing.writing !== null && !mine);
  const error = $derived(briefing.errorFor === id || !briefing.errorFor ? briefing.error : "");

  async function write() {
    if (await writeBriefing(id)) onwritten();
  }

  onMount(() => {
    checkBriefing();
  });
</script>

<div class="panel">
  <div class="card">
    <p class="eyebrow">Summary</p>
    <h2>A briefing of the whole paper</h2>
    <p class="lede">
      An overview, the main ideas and the takeaways, in about three minutes of listening.
      It's written on this Mac by a small language model, so the paper never leaves your computer.
    </p>

    {#if !briefing.checked}
      <p class="muted">Checking…</p>
    {:else if !briefing.installed}
      {#if briefing.downloading}
        <div class="progress" role="progressbar" aria-valuemin={0} aria-valuemax={100}
          aria-valuenow={Math.round((briefing.done * 100) / Math.max(1, briefing.total))}>
          <span style:width="{(briefing.done * 100) / Math.max(1, briefing.total)}%"></span>
        </div>
        <p class="muted">Downloading the model: {formatSize(briefing.done)} of {formatSize(briefing.total || briefing.size)}</p>
      {:else}
        <p>
          This needs the briefing model (Qwen3.5 4B), a one-time download of {formatSize(briefing.size)}.
        </p>
        <button class="primary" onclick={downloadBriefingModel}>Download the model</button>
      {/if}
    {:else if mine}
      <div class="progress" role="progressbar" aria-valuemin={0} aria-valuemax={100}
        aria-valuenow={Math.round(progressFraction(briefing.progress) * 100)}>
        <span style:width="{progressFraction(briefing.progress) * 100}%"></span>
      </div>
      <div class="row">
        <p class="muted" aria-live="polite">{progressText(briefing.progress)}</p>
        <button class="quiet" onclick={cancelBriefing}>Cancel</button>
      </div>
      <p class="muted small">This takes a few minutes. You can listen to something else meanwhile; it's saved when done.</p>
    {:else if busyElsewhere}
      <p class="muted">Another paper's briefing is being written. This one can start when it's done.</p>
    {:else}
      <button class="primary" onclick={write}>Write the briefing</button>
      <p class="muted small">Takes a few minutes, once. The briefing is saved with the paper.</p>
    {/if}

    {#if error}
      <p class="error" role="alert">{error}</p>
    {/if}
  </div>
</div>

<style>
  .panel {
    position: absolute;
    inset: 0;
    overflow-y: auto;
    display: grid;
    place-items: center;
    padding: 32px;
  }

  .card {
    max-width: 520px;
    display: grid;
    gap: 12px;
  }

  .eyebrow {
    margin: 0;
    font-size: var(--t-small);
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--signal);
  }

  h2 {
    margin: 0;
    font-family: var(--serif);
    font-size: var(--t-h2);
    font-weight: 600;
  }

  p {
    margin: 0;
  }

  .lede {
    font-family: var(--serif);
    font-size: 17px;
    line-height: 1.5;
    color: var(--ink-2);
    margin-bottom: 6px;
  }

  .primary {
    justify-self: start;
  }

  .muted {
    color: var(--ink-2);
  }

  .small {
    font-size: var(--t-small);
    color: var(--ink-3);
  }

  .row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
  }

  .progress {
    height: 6px;
    border-radius: 3px;
    background: var(--rule);
    overflow: hidden;
  }

  .progress span {
    display: block;
    height: 100%;
    background: var(--signal);
    transition: width 0.4s ease;
  }

  .error {
    color: var(--danger);
  }
</style>
