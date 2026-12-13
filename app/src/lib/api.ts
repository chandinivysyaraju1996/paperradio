import type { Backend, Unlisten } from "./backend";
import type { SaveKind } from "./backend";
import type {
  AppStatus, BriefingStatus, DictationStatus, ImportResult, LibraryEntry, Mode, Note, NoteView, PaperView,
  Settings, VoiceInfo,
} from "./types";

export const inApp = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

// Outside the app (vite dev in a browser) a mock backend stands in.
const backend: Promise<Backend> = inApp
  ? import("./tauri").then((m) => m.backend)
  : import("./mock").then((m) => m.backend);

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  return (await backend).invoke<T>(command, args);
}

export const api = {
  status: () => call<AppStatus>("status"),
  setup: (includePiper: boolean) => call<AppStatus>("setup", { includePiper }),
  listPapers: () => call<LibraryEntry[]>("list_papers"),
  importPdfs: (paths: string[]) => call<ImportResult>("import_pdfs", { paths }),
  deletePaper: (id: string) => call<void>("delete_paper", { id }),
  openPdf: (id: string) => call<void>("open_pdf", { id }),
  openPaper: (id: string, mode?: Mode) => call<PaperView>("open_paper", { id, mode: mode ?? null }),
  play: (id: string, mode: Mode, index: number, autoplay: boolean) =>
    call<void>("play", { id, mode, index, autoplay }),
  control: (action: "toggle" | "play" | "pause" | "stop") => call<void>("control", { action }),
  seek: (index: number) => call<void>("seek", { index }),
  say: (text?: string) => call<void>("say", { text: text ?? null }),
  getSettings: () => call<Settings>("get_settings"),
  saveSettings: (settings: Settings) => call<Settings>("save_settings", { settings }),
  voices: () => call<VoiceInfo[]>("voices"),
  getPronunciations: () => call<Record<string, string>>("get_pronunciations"),
  savePronunciations: (map: Record<string, string>) =>
    call<Record<string, string>>("save_pronunciations", { map }),
  exportAudio: (id: string, mode: Mode, path: string) =>
    call<void>("export_audio", { id, mode, path }),
  cancelExport: () => call<void>("cancel_export"),
  reveal: (path: string) => call<void>("reveal", { path }),

  listNotes: (id: string, mode: Mode) => call<NoteView[]>("list_notes", { id, mode }),
  addBookmark: (id: string, mode: Mode, index: number) =>
    call<NoteView>("add_bookmark", { id, mode, index }),
  editNote: (id: string, noteId: number, text: string) =>
    call<Note>("edit_note", { id, noteId, text }),
  deleteNote: (id: string, noteId: number) => call<void>("delete_note", { id, noteId }),
  notesMarkdown: (id: string) => call<string>("notes_markdown", { id }),
  exportNotes: (id: string, path: string) => call<string>("export_notes", { id, path }),
  dictationStatus: () => call<DictationStatus>("dictation_status"),
  setupDictation: () => call<void>("setup_dictation"),
  startDictation: (id: string, mode: Mode, index: number) =>
    call<void>("start_dictation", { id, mode, index }),
  stopDictation: () => call<NoteView | null>("stop_dictation"),
  cancelDictation: () => call<void>("cancel_dictation"),
  briefingStatus: () => call<BriefingStatus>("briefing_status"),
  setupBriefing: () => call<void>("setup_briefing"),
  writeBriefing: (id: string) => call<void>("write_briefing", { id }),
  cancelBriefing: () => call<void>("cancel_briefing"),

  listen: async <T>(event: string, handler: (payload: T) => void): Promise<Unlisten> =>
    (await backend).listen<T>(event, handler),
  pickPdfs: async () => (await backend).pickPdfs(),
  pickSavePath: async (name: string, kind: SaveKind = "audio") =>
    (await backend).pickSavePath(name, kind),
  confirm: async (message: string, okLabel: string) => (await backend).confirm(message, okLabel),
  onFileDrop: async (drop: (paths: string[]) => void, hover: (over: boolean) => void) =>
    (await backend).onFileDrop(drop, hover),
};

/** Error text from a rejected command. */
export function errorText(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
}
