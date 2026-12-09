<script lang="ts">
  // The progress bar, drawn as a radio tuning dial: each chapter is a station
  // mark, the needle is the sentence being read. Click or drag to tune in.
  import { chapterOf } from "./nav";

  let {
    total,
    starts,
    titles,
    index,
    onseek,
  }: {
    total: number;
    starts: number[];
    titles: string[];
    index: number;
    onseek: (index: number) => void;
  } = $props();

  let scale: HTMLDivElement;
  let hover = $state<number | null>(null);
  let dragging = $state(false);

  const MINOR_TICKS = 96;
  const pct = (i: number) => (total > 1 ? (i / (total - 1)) * 100 : 0);
  const stations = $derived(
    starts
      .map((s, c) => ({ s, c }))
      // Empty chapters share a start with the next one; keep the last.
      .filter(({ s, c }) => s < total && (c === starts.length - 1 || starts[c + 1] !== s)),
  );

  function indexAt(clientX: number): number {
    const r = scale.getBoundingClientRect();
    const f = Math.min(Math.max((clientX - r.left) / r.width, 0), 1);
    return Math.round(f * Math.max(total - 1, 0));
  }

  function down(e: PointerEvent) {
    if (!total) return;
    dragging = true;
    scale.setPointerCapture(e.pointerId);
    hover = indexAt(e.clientX);
  }

  function move(e: PointerEvent) {
    if (total) hover = indexAt(e.clientX);
  }

  function up(e: PointerEvent) {
    if (!dragging) return;
    dragging = false;
    onseek(indexAt(e.clientX));
  }

  function key(e: KeyboardEvent) {
    const jumps: Record<string, number> = {
      Home: 0,
      End: total - 1,
      PageUp: Math.max(index - 10, 0),
      PageDown: Math.min(index + 10, total - 1),
    };
    if (e.key in jumps) {
      e.preventDefault();
      onseek(jumps[e.key]);
    }
  }

  const label = (i: number) => titles[chapterOf(starts, i)] ?? "";
</script>

<div
  class="dial"
  role="slider"
  tabindex="0"
  aria-label="Position in the paper"
  aria-valuemin={0}
  aria-valuemax={Math.max(total - 1, 0)}
  aria-valuenow={index}
  aria-valuetext="Sentence {index + 1} of {total}, {label(index)}"
  onkeydown={key}
  onpointerdown={down}
  onpointermove={move}
  onpointerup={up}
  onpointerleave={() => !dragging && (hover = null)}
>
  <div class="scale" bind:this={scale}>
    {#each { length: MINOR_TICKS + 1 } as _, t}
      <span class="tick" class:long={t % 8 === 0} style:left="{(t / MINOR_TICKS) * 100}%"></span>
    {/each}
    {#each stations as { s, c } (c)}
      <span class="station" class:passed={s <= index} style:left="{pct(s)}%"></span>
    {/each}
    {#if hover !== null}
      <span class="ghost" style:left="{pct(hover)}%">
        <span class="tip">{label(hover)}</span>
      </span>
    {/if}
    <span class="needle" class:dragging style:left="{pct(index)}%"></span>
  </div>
</div>

<style>
  .dial {
    width: 100%;
    border-radius: 7px;
  }

  .scale {
    position: relative;
    height: 34px;
    border-radius: 7px;
    background: linear-gradient(var(--sheet), color-mix(in srgb, var(--sheet) 70%, var(--rule)));
    border: 1px solid var(--rule-strong);
    box-shadow: inset 0 1px 3px color-mix(in srgb, var(--ink) 10%, transparent);
    cursor: pointer;
    touch-action: none;
    margin: 0 1px;
  }

  .tick,
  .station,
  .needle,
  .ghost {
    position: absolute;
    transform: translateX(-50%);
  }

  .tick {
    bottom: 5px;
    width: 1px;
    height: 5px;
    background: var(--rule-strong);
  }

  .tick.long {
    height: 9px;
  }

  /* A chapter: a tall mark with a dot, like a station on the dial. */
  .station {
    top: 5px;
    bottom: 5px;
    width: 2px;
    background: var(--ink-3);
    border-radius: 1px;
  }

  .station::before {
    content: "";
    position: absolute;
    top: -1px;
    left: 50%;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    transform: translateX(-50%);
    background: var(--ink-3);
  }

  .station.passed,
  .station.passed::before {
    background: var(--ink);
  }

  .needle {
    top: -4px;
    bottom: -4px;
    width: 3px;
    border-radius: 2px;
    background: var(--signal);
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--sheet) 85%, transparent);
    transition: left 0.45s cubic-bezier(0.3, 0.7, 0.3, 1);
    pointer-events: none;
  }

  .needle.dragging {
    transition: none;
    opacity: 0.35;
  }

  .ghost {
    top: 0;
    bottom: 0;
    width: 1px;
    background: var(--signal);
    pointer-events: none;
  }

  .tip {
    position: absolute;
    bottom: calc(100% + 8px);
    left: 50%;
    transform: translateX(-50%);
    white-space: nowrap;
    max-width: 280px;
    overflow: hidden;
    text-overflow: ellipsis;
    background: var(--ink);
    color: var(--paper);
    font-size: var(--t-small);
    padding: 3px 8px;
    border-radius: 5px;
  }
</style>
