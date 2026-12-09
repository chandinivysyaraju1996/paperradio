import type { Backend, Unlisten } from "./backend";
import type {
  AppStatus, ImportResult, LibraryEntry, Mode, PaperView, Settings, VoiceInfo,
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

  listen: async <T>(event: string, handler: (payload: T) => void): Promise<Unlisten> =>
    (await backend).listen<T>(event, handler),
  pickPdfs: async () => (await backend).pickPdfs(),
  pickSavePath: async (name: string) => (await backend).pickSavePath(name),
  confirm: async (message: string, okLabel: string) => (await backend).confirm(message, okLabel),
  onFileDrop: async (drop: (paths: string[]) => void, hover: (over: boolean) => void) =>
    (await backend).onFileDrop(drop, hover),
};

/** Error text from a rejected command. */
export function errorText(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
}
