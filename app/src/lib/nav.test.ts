import { describe, expect, it } from "vitest";
import { chapterOf, chapterStarts, clampIndex, nextChapterTarget, previousChapterTarget } from "./nav";
import type { Script } from "./types";

const s = (n: number) =>
  Array.from({ length: n }, (_, i) => ({
    id: i, page: 0, text: "t", role: "body" as const, starts_paragraph: i === 0,
  }));

// Chapters of 3, 0 (empty), 4 and 2 sentences: starts 0, 3, 3, 7.
const script: Script = {
  title: "T",
  acronyms: {},
  chapters: [
    { title: "A", kind: "front", sentences: s(3) },
    { title: "B", kind: "abstract", sentences: [] },
    { title: "C", kind: "methods", sentences: s(4) },
    { title: "D", kind: "results", sentences: s(2) },
  ],
};
const starts = chapterStarts(script);

describe("nav", () => {
  it("finds chapter starts and the chapter of a sentence", () => {
    expect(starts).toEqual([0, 3, 3, 7]);
    expect(chapterOf(starts, 0)).toBe(0);
    expect(chapterOf(starts, 4)).toBe(2);
    expect(chapterOf(starts, 8)).toBe(3);
  });

  it("goes back to this chapter's start, or the previous one near the start", () => {
    expect(previousChapterTarget(starts, 6)).toBe(3);
    expect(previousChapterTarget(starts, 3)).toBe(0);
    expect(previousChapterTarget(starts, 8)).toBe(3);
    expect(previousChapterTarget(starts, 1)).toBe(0);
  });

  it("goes forward to the next chapter, skipping empty ones", () => {
    expect(nextChapterTarget(starts, 0, 9)).toBe(3);
    expect(nextChapterTarget(starts, 4, 9)).toBe(7);
    expect(nextChapterTarget(starts, 7, 9)).toBeNull();
  });

  it("clamps indices", () => {
    expect(clampIndex(-1, 9)).toBe(0);
    expect(clampIndex(20, 9)).toBe(8);
    expect(clampIndex(3, 0)).toBe(0);
  });
});
