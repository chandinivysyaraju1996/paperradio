import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { ask, open, save } from "@tauri-apps/plugin-dialog";
import type { Backend } from "./backend";

export const backend: Backend = {
  invoke: (command, args) => invoke(command, args),
  listen: async (event, handler) => listen(event, (e) => handler(e.payload as never)),
  async pickPdfs() {
    const picked = await open({
      multiple: true,
      directory: false,
      filters: [{ name: "PDF", extensions: ["pdf"] }],
    });
    if (!picked) return [];
    return Array.isArray(picked) ? picked : [picked];
  },
  pickSavePath: (defaultName, kind) =>
    save({
      defaultPath: defaultName,
      filters:
        kind === "markdown"
          ? [{ name: "Markdown", extensions: ["md"] }]
          : [{ name: "Audio", extensions: ["m4a", "wav"] }],
    }),
  confirm: (message, okLabel) => ask(message, { kind: "warning", okLabel, cancelLabel: "Cancel" }),
  onFileDrop: (drop, hover) =>
    getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      if (p.type === "enter" || p.type === "over") hover(true);
      else if (p.type === "leave") hover(false);
      else if (p.type === "drop") {
        hover(false);
        drop(p.paths);
      }
    }),
};
