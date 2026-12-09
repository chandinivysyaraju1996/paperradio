// Dictated notes: hold to record, let go to transcribe. Playback pauses while
// you talk (so the microphone doesn't hear the voice) and resumes after.
import { api, errorText } from "./api";
import type { Mode, NoteView, Progress } from "./types";

export type Phase =
  | "idle"
  | "needs-model"
  | "downloading"
  | "starting"
  | "recording"
  | "transcribing";

export const dictation = $state({
  phase: "idle" as Phase,
  level: 0,
  seconds: 0,
  done: 0,
  total: 0,
  /** Short confirmation shown after a note is saved (or nothing was heard). */
  message: "",
  error: "",
});

/** Longest note, matching the core's limit. */
export const MAX_SECONDS = 120;

let listening = false;
let onNote: ((note: NoteView) => void) | null = null;

/** Called with each note saved by dictation. */
export function setNoteHandler(fn: ((note: NoteView) => void) | null) {
  onNote = fn;
}
let resumeAfter = false;
let stopWanted = false;
let startedAt = 0;
let clock: ReturnType<typeof setInterval> | undefined;
let messageTimer: ReturnType<typeof setTimeout> | undefined;

async function listenOnce() {
  if (listening) return;
  listening = true;
  await api.listen<number>("dictation-level", (l) => (dictation.level = l));
  await api.listen<Progress>("dictation-setup", (p) => {
    dictation.done = p.done;
    dictation.total = p.total;
  });
}

export function flash(message: string) {
  dictation.message = message;
  clearTimeout(messageTimer);
  messageTimer = setTimeout(() => (dictation.message = ""), 3000);
}

/** True if the model is there; otherwise switches to the download prompt. */
async function ready(): Promise<boolean> {
  const s = await api.dictationStatus();
  dictation.total = s.size;
  if (s.installed) return true;
  dictation.phase = s.downloading ? "downloading" : "needs-model";
  return false;
}

export async function downloadModel() {
  await listenOnce();
  dictation.phase = "downloading";
  dictation.error = "";
  try {
    await api.setupDictation();
    dictation.phase = "idle";
    flash("Dictation is ready. Hold the microphone button or D to talk.");
  } catch (e) {
    dictation.phase = "needs-model";
    dictation.error = errorText(e);
  }
}

export function dismissSetup() {
  if (dictation.phase === "needs-model") dictation.phase = "idle";
  dictation.error = "";
}

/**
 * Starts recording a note on sentence `index`. `playing` says whether the
 * paper was playing, so it can resume once the note is saved.
 */
export async function begin(id: string, mode: Mode, index: number, playing: boolean) {
  if (dictation.phase !== "idle") return;
  await listenOnce();
  dictation.error = "";
  dictation.message = "";
  try {
    if (!(await ready())) return;
  } catch (e) {
    dictation.error = errorText(e);
    return;
  }
  dictation.phase = "starting";
  stopWanted = false;
  resumeAfter = playing;
  try {
    if (playing) await api.control("pause");
    await api.startDictation(id, mode, index);
  } catch (e) {
    dictation.phase = "idle";
    dictation.error = errorText(e);
    if (resumeAfter) api.control("play").catch(() => {});
    return;
  }
  dictation.phase = "recording";
  dictation.seconds = 0;
  startedAt = Date.now();
  clock = setInterval(() => {
    dictation.seconds = (Date.now() - startedAt) / 1000;
    if (dictation.seconds >= MAX_SECONDS) end();
  }, 200);
  // Let go before the microphone was ready: stop now.
  if (stopWanted) await end();
}

/** Stops recording and saves the transcribed note, if anything was said. */
export async function end(): Promise<NoteView | null> {
  if (dictation.phase === "starting") {
    stopWanted = true;
    return null;
  }
  if (dictation.phase !== "recording") return null;
  clearInterval(clock);
  dictation.phase = "transcribing";
  dictation.level = 0;
  let note: NoteView | null = null;
  try {
    note = await api.stopDictation();
    flash(note ? "Note saved" : "Didn't catch anything");
    if (note) onNote?.(note);
  } catch (e) {
    dictation.error = errorText(e);
  }
  dictation.phase = "idle";
  if (resumeAfter) api.control("play").catch(() => {});
  return note;
}

/** Throws away the recording. */
export async function cancel() {
  if (dictation.phase !== "recording" && dictation.phase !== "starting") return;
  clearInterval(clock);
  stopWanted = false;
  await api.cancelDictation().catch(() => {});
  dictation.phase = "idle";
  dictation.level = 0;
  flash("Note discarded");
  if (resumeAfter) api.control("play").catch(() => {});
}
