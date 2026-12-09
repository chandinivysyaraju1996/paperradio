<script lang="ts">
  import { onMount } from "svelte";
  import { api, errorText } from "./api";
  import { voiceLabel } from "./format";
  import { prefs, updateSettings } from "./stores.svelte";
  import type { AppStatus, Engine, VoiceInfo } from "./types";

  let { status, onclose }: { status: AppStatus; onclose: () => void } = $props();

  let dialog: HTMLDialogElement;
  let voices = $state<VoiceInfo[]>([]);
  let rows = $state<{ word: string; say: string }[]>([]);
  let saved = $state("");
  let error = $state("");

  const piperReady = $derived(status.assets.find((a) => a.id === "piper-lessac")?.installed ?? false);
  const accents = $derived([...new Set(voices.map((v) => v.accent))]);

  async function loadPronunciations() {
    const map = await api.getPronunciations();
    rows = Object.entries(map).map(([word, say]) => ({ word, say }));
    if (!rows.length) rows = [{ word: "", say: "" }];
  }

  async function savePronunciations() {
    try {
      const map = Object.fromEntries(rows.map((r) => [r.word, r.say]));
      const back = await api.savePronunciations(map);
      saved = `Saved ${Object.keys(back).length} ${Object.keys(back).length === 1 ? "word" : "words"}. Papers you open next use them.`;
      error = "";
    } catch (e) {
      error = errorText(e);
    }
  }

  async function tryWord(word: string) {
    if (!word.trim()) return;
    await savePronunciations();
    try {
      await api.say(word);
    } catch (e) {
      error = errorText(e);
    }
  }

  async function sample() {
    try {
      await api.say();
    } catch (e) {
      error = errorText(e);
    }
  }

  onMount(() => {
    dialog.showModal();
    api.voices().then((v) => (voices = v));
    loadPronunciations().catch((e) => (error = errorText(e)));
  });
</script>

<dialog bind:this={dialog} onclose={onclose} aria-labelledby="settings-title">
  <header>
    <h2 id="settings-title">Voice and pronunciation</h2>
    <button class="primary" onclick={() => dialog.close()}>Done</button>
  </header>

  {#if prefs.settings}
    {@const s = prefs.settings}
    <section>
      <h3>Voice</h3>
      <div class="engines">
        <label>
          <input
            type="radio"
            name="engine"
            checked={s.engine === "kokoro"}
            onchange={() => updateSettings({ engine: "kokoro" as Engine })} />
          Kokoro, natural and expressive
        </label>
        <label class:unavailable={!piperReady}>
          <input
            type="radio"
            name="engine"
            disabled={!piperReady}
            checked={s.engine === "piper"}
            onchange={() => updateSettings({ engine: "piper" as Engine })} />
          Piper, lighter and quicker
          {#if !piperReady}<span class="muted">(not downloaded)</span>{/if}
        </label>
      </div>
      {#if s.engine === "kokoro"}
        <div class="row">
          <label for="voice">Kokoro voice</label>
          <select
            id="voice"
            value={s.voice}
            onchange={(e) => updateSettings({ voice: (e.target as HTMLSelectElement).value })}>
            {#each accents as accent}
              <optgroup label={accent}>
                {#each voices.filter((v) => v.accent === accent) as v}
                  <option value={v.id}>{voiceLabel(v)}</option>
                {/each}
              </optgroup>
            {/each}
          </select>
          <button class="quiet" onclick={sample}>Play a sample</button>
        </div>
      {:else}
        <div class="row"><button class="quiet" onclick={sample}>Play a sample</button></div>
      {/if}
      <label class="check">
        <input
          type="checkbox"
          checked={s.keep_citations}
          onchange={(e) => updateSettings({ keep_citations: (e.target as HTMLInputElement).checked })} />
        Read citations aloud, such as [12] or (Smith et al., 2020)
      </label>
      {#if prefs.error}<p class="error">{prefs.error}</p>{/if}
    </section>
  {/if}

  <section>
    <h3>Pronunciations</h3>
    <p class="muted">
      When a word comes out wrong, spell it the way it should sound. Paper Radio uses this in every
      paper.
    </p>
    <table>
      <thead>
        <tr><th scope="col">Word</th><th scope="col">Say it as</th><th><span class="visually-hidden">Actions</span></th></tr>
      </thead>
      <tbody>
        {#each rows as row, i}
          <tr>
            <td><input type="text" bind:value={row.word} placeholder="Saccharomyces" aria-label="Word" /></td>
            <td><input type="text" bind:value={row.say} placeholder="sack-uh-ro-my-sees" aria-label="Say it as" /></td>
            <td class="actions">
              <button class="quiet" onclick={() => tryWord(row.word)} disabled={!row.word.trim()}>Try</button>
              <button class="quiet" onclick={() => (rows = rows.filter((_, j) => j !== i))} aria-label="Remove {row.word || 'row'}">Remove</button>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
    <div class="row">
      <button class="quiet" onclick={() => (rows = [...rows, { word: "", say: "" }])}>Add a word</button>
      <button class="primary" onclick={savePronunciations}>Save pronunciations</button>
    </div>
    {#if saved}<p class="muted" role="status">{saved}</p>{/if}
    {#if error}<p class="error" role="alert">{error}</p>{/if}
  </section>

  <p class="where muted">Papers, voices and settings are kept in {status.data_dir}.</p>
</dialog>

<style>
  dialog {
    width: min(620px, calc(100vw - 48px));
    max-height: calc(100vh - 80px);
    border: 1px solid var(--rule-strong);
    border-radius: 12px;
    background: var(--paper);
    color: var(--ink);
    padding: 0 26px 18px;
    box-shadow: 0 24px 60px color-mix(in srgb, var(--ink) 30%, transparent);
  }

  dialog::backdrop {
    background: color-mix(in srgb, var(--ink) 35%, transparent);
  }

  header {
    position: sticky;
    top: 0;
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 18px 0 12px;
    background: var(--paper);
    border-bottom: 1px solid var(--rule);
  }

  h2 {
    font-size: 22px;
  }

  section {
    padding: 16px 0 8px;
    border-bottom: 1px solid var(--rule);
  }

  h3 {
    font-size: 17px;
    margin-bottom: 10px;
  }

  .engines {
    display: grid;
    gap: 6px;
    margin-bottom: 12px;
  }

  .engines label,
  .check {
    display: flex;
    gap: 8px;
    align-items: center;
  }

  .unavailable {
    color: var(--ink-3);
  }

  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 10px 0;
  }

  .check {
    margin-top: 14px;
  }

  table {
    width: 100%;
    border-collapse: collapse;
  }

  th {
    text-align: left;
    font-weight: 600;
    font-size: var(--t-small);
    color: var(--ink-2);
    padding: 0 6px 4px 0;
  }

  td {
    padding: 3px 6px 3px 0;
  }

  td input {
    width: 100%;
  }

  .actions {
    white-space: nowrap;
    width: 1%;
  }

  .where {
    font-size: var(--t-small);
    margin: 14px 0 0;
  }
</style>
