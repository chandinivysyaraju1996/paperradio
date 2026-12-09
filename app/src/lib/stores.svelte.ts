// App-wide state: the player's status (pushed from Rust) and settings.
import { api, errorText } from "./api";
import type { RenderProgress, RenderReport, Settings, Status } from "./types";

export const player = $state<{ status: Status | null; error: string }>({
  status: null,
  error: "",
});

export const prefs = $state<{ settings: Settings | null; error: string }>({
  settings: null,
  error: "",
});

/** The audio export running in the background, if any. */
export const exporting = $state<{
  paperId: string | null;
  running: boolean;
  done: number;
  total: number;
  report: RenderReport | null;
  error: string;
}>({ paperId: null, running: false, done: 0, total: 0, report: null, error: "" });

let started = false;

/** Subscribes to player events once, and loads settings. */
export async function startApp() {
  if (started) return;
  started = true;
  await api.listen<Status>("player", (s) => {
    player.status = s;
    if (s.playing) player.error = "";
  });
  await api.listen<string>("player-error", (m) => (player.error = m));
  await api.listen<RenderProgress>("export-progress", (p) => {
    exporting.done = p.done;
    exporting.total = p.total;
  });
  await api.listen<RenderReport>("export-done", (r) => {
    exporting.running = false;
    exporting.report = r;
  });
  await api.listen<string>("export-error", (m) => {
    exporting.running = false;
    exporting.error = m;
  });
  prefs.settings = await api.getSettings();
}

/** Saves a settings change; the player picks up voice and speed changes. */
export async function updateSettings(change: Partial<Settings>) {
  if (!prefs.settings) return;
  const previous = prefs.settings;
  prefs.settings = { ...previous, ...change };
  try {
    prefs.settings = await api.saveSettings(prefs.settings);
    prefs.error = "";
  } catch (e) {
    prefs.settings = previous;
    prefs.error = errorText(e);
  }
}
