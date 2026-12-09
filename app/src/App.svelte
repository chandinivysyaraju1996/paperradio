<script lang="ts">
  import { onMount } from "svelte";
  import { api, errorText } from "./lib/api";
  import type { AppStatus } from "./lib/types";
  import { startApp } from "./lib/stores.svelte";
  import Setup from "./lib/Setup.svelte";
  import Library from "./lib/Library.svelte";
  import PaperPage from "./lib/PaperPage.svelte";
  import SettingsDialog from "./lib/SettingsDialog.svelte";

  let status = $state<AppStatus | null>(null);
  let openId = $state<string | null>(null);
  let settingsOpen = $state(false);
  let loadError = $state("");

  onMount(async () => {
    try {
      status = await api.status();
      if (status.ready) await startApp();
    } catch (e) {
      loadError = errorText(e);
    }
  });

  async function ready(s: AppStatus) {
    status = s;
    await startApp();
  }
</script>

<header class="titlebar" data-tauri-drag-region>
  <span class="name" data-tauri-drag-region>Paper Radio</span>
  {#if status?.ready}
    <button class="quiet" onclick={() => (settingsOpen = true)}>Voice and pronunciation</button>
  {/if}
</header>

<main>
  {#if loadError}
    <p class="error boot">Paper Radio couldn't start: {loadError}</p>
  {:else if status && !status.ready}
    <Setup {status} onready={ready} />
  {:else if status && openId}
    <PaperPage id={openId} onback={() => (openId = null)} />
  {:else if status}
    <Library onopen={(id) => (openId = id)} />
  {/if}
</main>

{#if settingsOpen && status}
  <SettingsDialog {status} onclose={() => (settingsOpen = false)} />
{/if}

<style>
  .titlebar {
    height: var(--titlebar);
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    /* Room for the window buttons on the left. */
    padding: 0 12px 0 84px;
    border-bottom: 1px solid var(--rule);
    user-select: none;
    -webkit-user-select: none;
  }

  .name {
    font-family: var(--serif);
    font-weight: 600;
    font-size: 15px;
  }

  .titlebar .quiet {
    font-size: var(--t-small);
  }

  main {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .boot {
    padding: 40px;
  }
</style>
