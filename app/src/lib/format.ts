import type { Mode, Script, SectionKind, VoiceInfo } from "./types";

/** About 900 characters a minute at normal speed (measured on Kokoro). */
export const CHARS_PER_MINUTE = 900;

export function minutesForChars(chars: number, speed = 1): number {
  return chars / CHARS_PER_MINUTE / Math.max(speed, 0.1);
}

/** Minutes of listening from sentence `from` to the end. */
export function minutesLeft(script: Script, from: number, speed = 1): number {
  let i = 0;
  let chars = 0;
  for (const c of script.chapters) {
    for (const s of c.sentences) {
      if (i >= from) chars += s.text.length;
      i++;
    }
  }
  return minutesForChars(chars, speed);
}

export function formatMinutes(minutes: number): string {
  if (minutes < 1) return "under a minute";
  const m = Math.round(minutes);
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  const rest = m % 60;
  return rest ? `${h} h ${rest} min` : `${h} h`;
}

export function formatSize(bytes: number): string {
  const mb = bytes / 1e6;
  if (mb >= 1000) return `${(mb / 1000).toFixed(1)} GB`;
  return mb >= 10 ? `${Math.round(mb)} MB` : `${mb.toFixed(1)} MB`;
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** "today", "yesterday", "3 Dec", or "3 Dec 2025" for other years. */
export function formatDay(unixSeconds: number, now = new Date()): string {
  const d = new Date(unixSeconds * 1000);
  const startOf = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const days = Math.round((startOf(now) - startOf(d)) / 86_400_000);
  if (days === 0) return "today";
  if (days === 1) return "yesterday";
  const base = `${d.getDate()} ${MONTHS[d.getMonth()]}`;
  return d.getFullYear() === now.getFullYear() ? base : `${base} ${d.getFullYear()}`;
}

export function voiceLabel(v: VoiceInfo): string {
  return `${v.name} (${v.accent} ${v.gender})`;
}

const KIND_NAMES: Record<SectionKind, string> = {
  front: "Title",
  abstract: "Abstract",
  introduction: "Introduction",
  background: "Background",
  methods: "Methods",
  results: "Results",
  discussion: "Discussion",
  conclusion: "Conclusion",
  references: "References",
  acknowledgements: "Acknowledgements",
  appendix: "Appendix",
  contents: "Contents and lists",
  statements: "Funding and declarations",
  other: "Other sections",
};

export function kindName(kind: SectionKind): string {
  return KIND_NAMES[kind];
}

export function modeName(mode: Mode): string {
  switch (mode.kind) {
    case "full":
      return "Whole paper";
    case "skim":
      return "Skim";
    case "summary":
      return "Summary";
    case "sections":
      return mode.sections.map(kindName).join(", ");
  }
}

export const SPEEDS = [0.75, 1, 1.25, 1.5, 1.75, 2];

export function formatSpeed(speed: number): string {
  return `${Number(speed.toFixed(2))}×`;
}
