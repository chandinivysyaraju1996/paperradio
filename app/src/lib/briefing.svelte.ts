// AI briefings (Summary mode): downloading the model and writing a paper's
// briefing. Writing takes minutes, so the state lives here and survives
// leaving the paper and coming back.
import { api, errorText } from "./api";
import type { BriefingEvent, BriefingProgress, Progress } from "./types";

export const briefing = $state({
  checked: false,
  installed: false,
  downloading: false,
  size: 0,
  done: 0,
  total: 0,
  /** Paper being written, and how far it got. */
  writing: null as string | null,
  progress: null as BriefingProgress | null,
  error: "",
  /** Paper the error belongs to. */
  errorFor: null as string | null,
});

let listening = false;
async function listenOnce() {
  if (listening) return;
  listening = true;
  await api.listen<Progress>("briefing-setup", (p) => {
    briefing.done = p.done;
    briefing.total = p.total;
  });
  await api.listen<BriefingEvent>("briefing-progress", (e) => {
    briefing.writing = e.id;
    const { id: _, ...progress } = e;
    briefing.progress = progress as BriefingProgress;
  });
}

export async function checkBriefing() {
  await listenOnce();
  try {
    const s = await api.briefingStatus();
    briefing.installed = s.installed;
    briefing.downloading = s.downloading;
    briefing.size = s.size;
    briefing.writing = s.writing;
    if (!s.writing) briefing.progress = null;
    briefing.checked = true;
  } catch (e) {
    briefing.error = errorText(e);
  }
}

export async function downloadBriefingModel() {
  await listenOnce();
  briefing.downloading = true;
  briefing.error = "";
  briefing.errorFor = null;
  try {
    await api.setupBriefing();
    briefing.installed = true;
  } catch (e) {
    briefing.error = errorText(e);
  } finally {
    briefing.downloading = false;
  }
}

/** Writes the briefing for `id`; resolves true once it's saved. */
export async function writeBriefing(id: string): Promise<boolean> {
  await listenOnce();
  briefing.writing = id;
  briefing.progress = { stage: "loading" };
  briefing.error = "";
  briefing.errorFor = null;
  try {
    await api.writeBriefing(id);
    return true;
  } catch (e) {
    const text = errorText(e);
    if (text !== "Stopped") {
      briefing.error = text;
      briefing.errorFor = id;
    }
    return false;
  } finally {
    if (briefing.writing === id) {
      briefing.writing = null;
      briefing.progress = null;
    }
  }
}

export const cancelBriefing = () => api.cancelBriefing();

/** One line on how far writing has got. */
export function progressText(p: BriefingProgress | null): string {
  if (!p || p.stage === "loading") return "Loading the model";
  if (p.stage === "reading") return "Reading the paper";
  return p.words ? `Writing, ${p.words} words so far` : "Writing";
}

/** 0–1 for a progress bar: reading is most of the wait. */
export function progressFraction(p: BriefingProgress | null): number {
  if (!p || p.stage === "loading") return 0.02;
  if (p.stage === "reading") return 0.05 + 0.5 * (p.done / Math.max(1, p.total));
  return Math.min(0.98, 0.55 + 0.43 * (p.words / 420));
}
