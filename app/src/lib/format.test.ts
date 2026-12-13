import { describe, expect, it } from "vitest";
import {
  formatDay, formatMinutes, formatSize, formatSpeed, minutesLeft, modeName, voiceLabel,
} from "./format";
import type { Script } from "./types";

const script: Script = {
  title: "T",
  acronyms: {},
  chapters: [
    {
      title: "A",
      kind: "abstract",
      sentences: [
        { id: 0, page: 0, text: "x".repeat(900), role: "body", starts_paragraph: true },
        { id: 1, page: 0, text: "x".repeat(900), role: "body", starts_paragraph: false },
      ],
    },
  ],
};

describe("format", () => {
  it("estimates minutes left at a speed", () => {
    expect(minutesLeft(script, 0)).toBe(2);
    expect(minutesLeft(script, 1)).toBe(1);
    expect(minutesLeft(script, 0, 2)).toBe(1);
    expect(minutesLeft(script, 5)).toBe(0);
  });

  it("formats durations", () => {
    expect(formatMinutes(0.4)).toBe("under a minute");
    expect(formatMinutes(12.4)).toBe("12 min");
    expect(formatMinutes(65)).toBe("1 h 5 min");
    expect(formatMinutes(120)).toBe("2 h");
  });

  it("formats sizes", () => {
    expect(formatSize(349_886_476)).toBe("350 MB");
    expect(formatSize(3_540_999)).toBe("3.5 MB");
    expect(formatSize(2_740_937_888)).toBe("2.7 GB");
  });

  it("formats days relative to now", () => {
    const now = new Date(2026, 11, 9, 15, 0);
    const at = (y: number, m: number, d: number) => new Date(y, m, d, 9).getTime() / 1000;
    expect(formatDay(at(2026, 11, 9), now)).toBe("today");
    expect(formatDay(at(2026, 11, 8), now)).toBe("yesterday");
    expect(formatDay(at(2026, 10, 3), now)).toBe("3 Nov");
    expect(formatDay(at(2025, 11, 3), now)).toBe("3 Dec 2025");
  });

  it("names modes, voices and speeds", () => {
    expect(modeName({ kind: "skim" })).toBe("Skim");
    expect(modeName({ kind: "summary" })).toBe("Summary");
    expect(modeName({ kind: "sections", sections: ["methods", "results"] })).toBe("Methods, Results");
    expect(voiceLabel({ id: "af_heart", name: "Heart", accent: "American", gender: "female" }))
      .toBe("Heart (American female)");
    expect(formatSpeed(1)).toBe("1×");
    expect(formatSpeed(1.25)).toBe("1.25×");
  });
});
