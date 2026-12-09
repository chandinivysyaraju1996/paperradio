import type { Script } from "./types";

/** Index of the first sentence of each chapter (empty chapters share the next start). */
export function chapterStarts(script: Script): number[] {
  const starts: number[] = [];
  let i = 0;
  for (const c of script.chapters) {
    starts.push(i);
    i += c.sentences.length;
  }
  return starts;
}

export function sentenceCount(script: Script): number {
  return script.chapters.reduce((n, c) => n + c.sentences.length, 0);
}

/** Chapter containing sentence `index`. */
export function chapterOf(starts: number[], index: number): number {
  let c = 0;
  for (let i = 0; i < starts.length; i++) if (starts[i] <= index) c = i;
  return c;
}

/**
 * Where "previous chapter" goes: the start of this chapter, or of the one
 * before when we're already at (or just past) the start — like a music player.
 */
export function previousChapterTarget(starts: number[], index: number): number {
  const c = chapterOf(starts, index);
  if (index - starts[c] > 1) return starts[c];
  for (let p = c - 1; p >= 0; p--) if (starts[p] < starts[c]) return starts[p];
  return 0;
}

/** Start of the next non-empty chapter, or null at the last one. */
export function nextChapterTarget(starts: number[], index: number, total: number): number | null {
  for (const s of starts) if (s > index && s < total) return s;
  return null;
}

/** Clamp a sentence index into the script. */
export function clampIndex(index: number, total: number): number {
  return Math.max(0, Math.min(index, Math.max(total - 1, 0)));
}
