<script lang="ts">
  import { api, errorText } from "./api";
  import { formatSize } from "./format";
  import type { AppStatus, SetupProgress } from "./types";

  let { status, onready }: { status: AppStatus; onready: (s: AppStatus) => void } = $props();

  let withPiper = $state(false);
  let progress = $state<Record<string, number>>({});
  let running = $state(false);
  let error = $state("");

  const wanted = (id: string, required: boolean) => required || (withPiper && id === "piper-lessac");
  const needed = $derived(status.assets.filter((a) => !a.installed && wanted(a.id, a.required)));
  const totalBytes = $derived(needed.reduce((n, a) => n + a.size, 0));
  const doneBytes = $derived(needed.reduce((n, a) => n + Math.min(progress[a.id] ?? 0, a.size), 0));

  async function download() {
    running = true;
    error = "";
    const stop = await api.listen<SetupProgress>("setup-progress", (p) => {
      progress[p.id] = p.done;
    });
    try {
      onready(await api.setup(withPiper));
    } catch (e) {
      error = errorText(e);
    } finally {
      stop();
      running = false;
    }
  }

  function rowState(id: string, installed: boolean, size: number, required: boolean): string {
    if (installed) return "Ready";
    if (!wanted(id, required)) return "Not needed";
    const done = progress[id] ?? 0;
    if (done >= size) return "Checking";
    if (done > 0) return `${Math.round((done / size) * 100)}%`;
    return formatSize(size);
  }
</script>

<section class="setup">
  <h1>Hear your papers without sending them anywhere.</h1>
  <p class="lede">
    Paper Radio reads PDFs aloud on this computer. Before the first paper it needs a PDF reader
    and a voice. This is the only time it uses the internet.
  </p>

  <ul class="downloads">
    {#each status.assets as a (a.id)}
      {@const done = a.installed ? a.size : Math.min(progress[a.id] ?? 0, a.size)}
      <li class:skip={!a.installed && !wanted(a.id, a.required)}>
        <span class="what">{a.description}</span>
        <span class="state">{rowState(a.id, a.installed, a.size, a.required)}</span>
        <span class="track" aria-hidden="true"><span style:width="{(done / a.size) * 100}%"></span></span>
      </li>
    {/each}
  </ul>

  {#if status.assets.some((a) => !a.required && !a.installed)}
    <label class="option">
      <input type="checkbox" bind:checked={withPiper} disabled={running} />
      Also get Piper, a lighter voice that's quicker on older computers
    </label>
  {/if}

  <div class="actions">
    <button class="primary" onclick={download} disabled={running || totalBytes === 0}>
      {#if running}
        Downloading {formatSize(doneBytes)} of {formatSize(totalBytes)}
      {:else}
        Download {formatSize(totalBytes)}
      {/if}
    </button>
  </div>

  {#if error}
    <p class="error" role="alert">
      The download stopped: {error}. Try again and it picks up where it left off.
    </p>
  {/if}

  <p class="fine">
    Every file is checked against a known SHA-256 fingerprint before it's used. Everything is kept
    in {status.data_dir}.
  </p>
</section>

<style>
  .setup {
    max-width: 620px;
    margin: auto;
    padding: 48px 32px;
  }

  h1 {
    font-size: 40px;
    line-height: 1.12;
    letter-spacing: -0.02em;
    max-width: 14em;
  }

  .lede {
    font-family: var(--serif);
    font-size: 19px;
    line-height: 1.55;
    color: var(--ink-2);
    margin: 18px 0 30px;
  }

  .downloads {
    list-style: none;
    margin: 0 0 18px;
    padding: 0;
    border-top: 1px solid var(--rule);
  }

  li {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 4px 16px;
    padding: 12px 0 10px;
    border-bottom: 1px solid var(--rule);
  }

  li.skip {
    color: var(--ink-3);
  }

  .state {
    font-variant-numeric: tabular-nums;
    color: var(--ink-2);
  }

  .track {
    grid-column: 1 / -1;
    height: 3px;
    background: var(--rule);
    border-radius: 2px;
    overflow: hidden;
  }

  .track span {
    display: block;
    height: 100%;
    background: var(--signal);
    transition: width 0.3s ease;
  }

  li.skip .track {
    visibility: hidden;
  }

  .option {
    display: flex;
    gap: 8px;
    align-items: center;
    color: var(--ink-2);
  }

  .actions {
    margin: 26px 0 8px;
  }

  .actions .primary {
    padding: 11px 22px;
    font-size: 15px;
    font-variant-numeric: tabular-nums;
  }

  .fine {
    color: var(--ink-3);
    font-size: var(--t-small);
    margin-top: 28px;
    max-width: 46em;
  }
</style>
