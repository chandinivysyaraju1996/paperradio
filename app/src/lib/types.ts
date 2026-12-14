// Shapes of the data the Rust side sends. Field names match serde output.

export type SectionKind =
  | "front" | "abstract" | "introduction" | "background" | "methods" | "results"
  | "discussion" | "conclusion" | "references" | "acknowledgements" | "appendix"
  | "contents" | "statements" | "other";

export type Mode =
  | { kind: "full" }
  | { kind: "skim" }
  | { kind: "summary" }
  | { kind: "sections"; sections: SectionKind[] };

export type Role = "heading" | "body" | "caption" | "skipped";

export interface Sentence {
  id: number;
  page: number;
  text: string;
  role: Role;
  starts_paragraph: boolean;
}

export interface Chapter {
  title: string;
  kind: SectionKind;
  sentences: Sentence[];
}

export interface Script {
  title: string;
  chapters: Chapter[];
  acronyms: Record<string, string>;
}

export interface PaperMeta {
  id: string;
  title: string;
  file_name: string;
  added: number;
}

export interface LibraryEntry extends PaperMeta {
  progress: number;
  last_opened: number | null;
}

export interface PaperView {
  meta: PaperMeta;
  mode: Mode;
  mode_key: string;
  script: Script;
  kinds: SectionKind[];
  position: number;
  /** About the AI briefing (Summary mode), once one has been written. */
  briefing: BriefingInfo | null;
  /** Pages read with OCR because they were scanned images. */
  scanned_pages: number;
}

export interface BriefingInfo {
  model: string;
  created: number;
  /** The paper was too long for the model and was shortened first. */
  condensed: boolean;
}

export interface BriefingStatus {
  installed: boolean;
  downloading: boolean;
  size: number;
  /** Paper whose briefing is being written. */
  writing: string | null;
}

export type BriefingProgress =
  | { stage: "loading" }
  | { stage: "reading"; done: number; total: number }
  | { stage: "writing"; words: number };

export type BriefingEvent = BriefingProgress & { id: string };

export interface Status {
  tag: string | null;
  index: number;
  total: number;
  sentence_id: number | null;
  chapter: number | null;
  playing: boolean;
  buffering: boolean;
  finished: boolean;
  speed: number;
}

export interface AssetStatus {
  id: string;
  description: string;
  size: number;
  installed: boolean;
  required: boolean;
}

export interface AppStatus {
  data_dir: string;
  assets: AssetStatus[];
  ready: boolean;
}

export interface SetupProgress {
  id: string;
  done: number;
  total: number;
}

export type Engine = "kokoro" | "piper";

export interface Settings {
  engine: Engine;
  voice: string;
  speed: number;
  keep_citations: boolean;
}

export interface VoiceInfo {
  id: string;
  name: string;
  accent: string;
  gender: string;
}

/** While scanned pages are read with OCR during an import. */
export interface ImportProgress {
  file: string;
  done: number;
  total: number;
}

export interface ImportResult {
  imported: PaperMeta[];
  failed: { file: string; error: string }[];
}

export interface RenderProgress {
  done: number;
  total: number;
  chapter: string;
}

export interface RenderReport {
  output: string;
  chapters_file: string;
  seconds: number;
  elapsed: number;
  skipped: [number, string][];
  chapters: { start_seconds: number; title: string }[];
}

export type NoteKind = "bookmark" | "dictation";

export interface Note {
  id: number;
  kind: NoteKind;
  created: number;
  text: string;
  quote: string;
  chapter: string;
  section: SectionKind;
  page: number;
  mode: string;
  index: number;
}

/** A note plus where its sentence is in the mode being listened to. */
export interface NoteView extends Note {
  at: number | null;
}

export interface DictationStatus {
  installed: boolean;
  downloading: boolean;
  size: number;
}

export interface Progress {
  done: number;
  total: number;
}
