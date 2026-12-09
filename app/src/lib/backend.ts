// The two backends (the real app, and a mock for previewing the UI in a
// browser) share this interface.

export type Unlisten = () => void;

/** What a save dialog is for: picks the file type filter. */
export type SaveKind = "audio" | "markdown";

export interface Backend {
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  listen<T>(event: string, handler: (payload: T) => void): Promise<Unlisten>;
  pickPdfs(): Promise<string[]>;
  pickSavePath(defaultName: string, kind: SaveKind): Promise<string | null>;
  confirm(message: string, okLabel: string): Promise<boolean>;
  /** Files dragged onto the window. `hover` reports whether files are over it. */
  onFileDrop(drop: (paths: string[]) => void, hover: (over: boolean) => void): Promise<Unlisten>;
}
