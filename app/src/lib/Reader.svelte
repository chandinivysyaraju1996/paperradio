<script lang="ts">
  // The paper as it will be read: headings, paragraphs, captions. The sentence
  // being spoken gets a highlighter swipe and stays in view unless you scroll
  // away. Click any sentence to hear it from there.
  import { onMount, tick } from "svelte";
  import type { Role, Script } from "./types";

  let {
    script,
    index,
    noted = new Set<number>(),
    onpick,
  }: { script: Script; index: number; noted?: Set<number>; onpick: (i: number) => void } = $props();

  type Block = {
    kind: Role;
    heading?: string;
    level?: 1 | 2;
    items: { i: number; text: string }[];
  };

  const chapters = $derived.by(() => {
    let i = 0;
    return script.chapters.map((ch, c) => {
      const blocks: Block[] = [];
      if (ch.sentences[0]?.role !== "heading") {
        blocks.push({ kind: "heading", heading: ch.title, level: c === 0 ? 1 : 2, items: [] });
      }
      for (const s of ch.sentences) {
        const last = blocks[blocks.length - 1];
        if (s.role === "heading") {
          blocks.push({
            kind: "heading",
            heading: ch.title,
            level: c === 0 ? 1 : 2,
            items: [{ i, text: s.text }],
          });
        } else if (!last || s.starts_paragraph || last.kind !== s.role) {
          blocks.push({ kind: s.role, items: [{ i, text: s.text }] });
        } else {
          last.items.push({ i, text: s.text });
        }
        i++;
      }
      return blocks;
    });
  });

  let scroller: HTMLElement;
  let follow = $state(true);
  let quietUntil = 0;
  const reduceMotion =
    typeof matchMedia !== "undefined" && matchMedia("(prefers-reduced-motion: reduce)").matches;

  function scrollToCurrent(smooth: boolean) {
    const el = scroller?.querySelector(`[data-i="${index}"]`);
    if (!el) return;
    quietUntil = Date.now() + 700;
    el.scrollIntoView({ block: "center", behavior: smooth && !reduceMotion ? "smooth" : "auto" });
  }

  // Keep the current sentence in view while following.
  $effect(() => {
    void index;
    if (follow) scrollToCurrent(true);
  });

  function userScrolled() {
    if (Date.now() > quietUntil) follow = false;
  }

  function resume() {
    follow = true;
    scrollToCurrent(true);
  }

  function click(e: MouseEvent) {
    const el = (e.target as HTMLElement).closest<HTMLElement>("[data-i]");
    if (!el || window.getSelection()?.toString()) return;
    follow = true;
    onpick(Number(el.dataset.i));
  }

  onMount(async () => {
    await tick();
    scrollToCurrent(false);
  });
</script>

<!-- Sentences are picked with the mouse; keyboard users move with the arrow keys and the dial. -->
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<article
  class="reader"
  bind:this={scroller}
  onwheel={userScrolled}
  ontouchmove={userScrolled}
  onclick={click}
>
  <div class="column">
    {#each chapters as blocks, c (c)}
      <section>
        {#each blocks as b}
          {#if b.kind === "heading"}
            {@const i = b.items[0]?.i}
            {#if b.level === 1}
              <h1><span class="s" data-i={i} class:now={i !== undefined && i === index} class:noted={i !== undefined && noted.has(i)}>{b.heading}</span></h1>
            {:else}
              <h2><span class="s" data-i={i} class:now={i !== undefined && i === index} class:noted={i !== undefined && noted.has(i)}>{b.heading}</span></h2>
            {/if}
          {:else if b.kind === "skipped"}
            <p class="skipped">
              <span class="s" data-i={b.items[0].i} class:now={b.items[0].i === index}>Equation skipped</span>
            </p>
          {:else}
            <p class:caption={b.kind === "caption"}>
              {#each b.items as it (it.i)}
                <span class="s" data-i={it.i} class:now={it.i === index} class:noted={noted.has(it.i)}>{it.text}</span>{" "}
              {/each}
            </p>
          {/if}
        {/each}
      </section>
    {/each}
  </div>
</article>

{#if !follow}
  <button class="follow" onclick={resume}>Go to the sentence being read</button>
{/if}

<style>
  .reader {
    height: 100%;
    overflow-y: auto;
    padding: 40px 48px 30vh;
  }

  .column {
    max-width: 34em;
    margin: 0 auto;
    font-family: var(--serif);
    font-size: var(--t-read);
    line-height: 1.68;
  }

  h1 {
    font-size: var(--t-h1);
    line-height: 1.15;
    margin-bottom: 28px;
    letter-spacing: -0.02em;
  }

  h2 {
    font-size: var(--t-h2);
    line-height: 1.25;
    margin: 44px 0 12px;
  }

  p {
    margin: 0 0 1em;
    text-wrap: pretty;
  }

  /* Captions read after the section text, so they're set apart. */
  .caption {
    font-family: var(--sans);
    font-size: 15px;
    line-height: 1.55;
    color: var(--ink-2);
    border-left: 2px solid var(--rule-strong);
    padding-left: 14px;
  }

  .skipped {
    font-family: var(--sans);
    font-size: var(--t-small);
    color: var(--ink-3);
  }

  .skipped .s {
    border: 1px dashed var(--rule-strong);
    border-radius: 4px;
    padding: 1px 8px;
  }

  [data-i] {
    cursor: pointer;
  }

  h1 .s,
  h2 .s {
    padding: 0 0.1em;
    margin: 0 -0.1em;
  }

  .s:hover {
    text-decoration: underline dotted var(--ink-3);
    text-underline-offset: 0.2em;
  }

  /* The highlighter: a swipe from left to right as each sentence begins. */
  .s {
    background-image: linear-gradient(
      100deg,
      transparent 0,
      var(--hi) 0.3em,
      var(--hi) calc(100% - 0.3em),
      transparent 100%
    );
    background-repeat: no-repeat;
    background-size: 0% 88%;
    background-position: 0 70%;
    -webkit-box-decoration-break: clone;
    box-decoration-break: clone;
    transition: background-size 0.55s cubic-bezier(0.25, 0.8, 0.3, 1);
  }

  .now {
    background-size: 100% 88%;
    color: var(--hi-ink);
  }

  /* Sentences with a note get a blue rule under them. */
  .noted {
    box-shadow: inset 0 -2px 0 color-mix(in srgb, var(--signal) 70%, transparent);
  }

  .follow {
    position: absolute;
    right: 24px;
    bottom: 16px;
    background: var(--ink);
    color: var(--paper);
    border-radius: 999px;
    padding: 7px 14px;
    font-size: var(--t-small);
    box-shadow: 0 4px 14px color-mix(in srgb, var(--ink) 25%, transparent);
  }
</style>
