// A stand-in backend for previewing the UI in a plain browser (`npm run dev`).
// Add `?setup` to the URL to see the first-run download screen, `?nodictation`
// to see the dictation model download, `?nobriefing` for the briefing model's,
// `?scanned` to add and open papers as if they were scanned.
import type { Backend } from "./backend";
import type {
  AppStatus, LibraryEntry, Mode, NoteKind, NoteView, PaperView, Role, Script, SectionKind,
  Settings, Status, VoiceInfo,
} from "./types";

type Handler = (payload: unknown) => void;
const handlers = new Map<string, Set<Handler>>();
const emit = (event: string, payload: unknown) =>
  handlers.get(event)?.forEach((h) => h(payload));

const DAY = 86_400;
const now = Math.floor(Date.now() / 1000);

const papers: LibraryEntry[] = [
  {
    id: "a1b2c3d4e5f60718", title: "Deep Residual Learning for Image Recognition",
    file_name: "1512.03385v1.pdf", added: now - 2 * DAY, progress: 0.42, last_opened: now - 3600,
  },
  {
    id: "0f1e2d3c4b5a6978", title: "Attention Is All You Need",
    file_name: "1706.03762v7.pdf", added: now - 9 * DAY, progress: 1, last_opened: now - 5 * DAY,
  },
  {
    id: "9988776655443322", title: "Highly accurate protein structure prediction with AlphaFold",
    file_name: "s41586-021-03819-2.pdf", added: now - 40 * DAY, progress: 0, last_opened: null,
  },
];

type Para = [Role, string];
const sample: [string, SectionKind, Para[], string?][] = [
  ["Deep Residual Learning for Image Recognition", "front", []],
  ["Abstract", "abstract", [
    ["body", "Deeper neural networks are harder to train. We present a residual learning framework that makes it easier to train networks far deeper than those used before. Instead of learning unreferenced functions, each layer learns a residual with reference to its input. We show that these residual networks are easier to optimize and gain accuracy from considerably greater depth. On the ImageNet dataset we evaluate residual nets with a depth of up to 152 layers, eight times deeper than V G G nets, while still having lower complexity."],
  ]],
  ["1. Introduction", "introduction", [
    ["body", "Deep convolutional neural networks have led to a series of breakthroughs in image classification. Deep networks naturally integrate low, mid and high level features and classifiers in an end-to-end, multi-layer fashion. Recent evidence reveals that network depth is of crucial importance."],
    ["body", "Driven by the significance of depth, a question arises: is learning better networks as easy as stacking more layers? An obstacle to answering this question was the notorious problem of vanishing gradients, which hamper convergence from the beginning. This problem, however, has been largely addressed by normalized initialization and intermediate normalization layers."],
    ["body", "When deeper networks are able to start converging, a degradation problem has been exposed. With the network depth increasing, accuracy gets saturated and then degrades rapidly. Unexpectedly, such degradation is not caused by overfitting, and adding more layers to a suitably deep model leads to higher training error."],
    ["caption", "Figure 1: Training error, left, and test error, right, on CIFAR-10 with 20-layer and 56-layer plain networks."],
  ], "Introduction."],
  ["3. Deep Residual Learning", "methods", [
    ["body", "Let us consider H of x as an underlying mapping to be fit by a few stacked layers, with x denoting the inputs to the first of these layers. If one hypothesizes that multiple nonlinear layers can asymptotically approximate complicated functions, then it is equivalent to hypothesize that they can approximate the residual functions."],
    ["skipped", "Equation skipped."],
    ["body", "The shortcut connections introduce neither extra parameters nor computation complexity. This is not only attractive in practice but also important in our comparisons between plain and residual networks."],
  ], "Deep Residual Learning."],
  ["4. Experiments", "results", [
    ["body", "We evaluate our method on the ImageNet 2012 classification dataset that consists of 1000 classes. The models are trained on the 1.28 million training images, and evaluated on the 50 thousand validation images."],
    ["body", "The 34-layer residual net is better than the 18-layer residual net by 2.8 percent. More importantly, the 34-layer residual net exhibits considerably lower training error and is generalizable to the validation data."],
  ], "Experiments."],
  ["5. Conclusion", "conclusion", [
    ["body", "We have shown that residual learning eases the training of very deep networks. Our ensemble of residual nets won first place in the classification task, with 3.57 percent error on the ImageNet test set."],
  ], "Conclusion."],
];

function buildScript(mode: Mode): Script {
  let id = 0;
  const keep = (k: SectionKind) =>
    mode.kind === "full" ? true
      : mode.kind === "skim" ? ["front", "abstract", "conclusion"].includes(k)
      : mode.kind === "summary" ? briefed || k === "front"
        : k === "front" || mode.sections.includes(k);
  const source: typeof sample = mode.kind === "summary" && briefed
    ? [sample[0], ...mockBriefing]
    : sample;
  const chapters = source.filter(([, k]) => keep(k)).map(([title, kind, paras, spoken]) => {
    const sentences = [{
      id: id++, page: 0, text: spoken ?? `${title}.`, role: "heading" as Role, starts_paragraph: true,
    }];
    for (const [role, text] of paras) {
      text.split(/(?<=\.)\s+(?=[A-Z0-9])/).forEach((t, i) =>
        sentences.push({ id: id++, page: 1, text: t, role, starts_paragraph: i === 0 }));
    }
    return { title, kind, sentences };
  });
  return {
    title: sample[0][0],
    chapters,
    acronyms: { CNN: "convolutional neural network", VGG: "Visual Geometry Group" },
  };
}

let settings: Settings = { engine: "kokoro", voice: "af_heart", speed: 1, keep_citations: false };
let pronunciations: Record<string, string> = { CRISPR: "crisper", ImageNet: "image net" };
const status: Status = {
  tag: null, index: 0, total: 0, sentence_id: null, chapter: null,
  playing: false, buffering: false, finished: false, speed: 1,
};
let tracks: { chapter: number }[] = [];
let timer: ReturnType<typeof setInterval> | undefined;

function publish() {
  const t = tracks[status.index];
  status.chapter = t ? t.chapter : null;
  status.sentence_id = t ? status.index : null;
  status.finished = status.total > 0 && status.index >= status.total;
  emit("player", { ...status });
}

function tick() {
  if (!status.playing) return;
  status.index += 1;
  if (status.index >= status.total) status.playing = false;
  publish();
}

const setupNeeded = typeof location !== "undefined" && location.search.includes("setup");
const assets = [
  { id: "pdfium", description: "PDFium (reads PDFs)", size: 3_540_999, installed: !setupNeeded, required: true },
  { id: "kokoro", description: "Kokoro voice", size: 349_886_476, installed: !setupNeeded, required: true },
  { id: "piper-lessac", description: "Piper voice, lighter", size: 20_969_179, installed: false, required: false },
];
const appStatus = (): AppStatus => ({
  data_dir: "~/Library/Application Support/PaperRadio",
  assets: assets.map((a) => ({ ...a })),
  ready: assets[0].installed && assets[1].installed,
});

const voices: VoiceInfo[] = [
  ["af_alloy", "Alloy"], ["af_bella", "Bella"], ["af_heart", "Heart"], ["af_nicole", "Nicole"],
  ["am_adam", "Adam"], ["am_michael", "Michael"], ["bf_emma", "Emma"], ["bm_george", "George"],
].map(([id, name]) => ({
  id, name,
  accent: id.startsWith("b") ? "British" : "American",
  gender: id[1] === "m" ? "male" : "female",
}));

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

const commands: Record<string, (args: Record<string, unknown>) => unknown> = {
  status: () => appStatus(),
  async setup(args) {
    for (const a of assets) {
      if (a.installed || (!a.required && !args.includePiper)) continue;
      for (let i = 1; i <= 10; i++) {
        await wait(150);
        emit("setup-progress", { id: a.id, done: (a.size * i) / 10, total: a.size });
      }
      a.installed = true;
    }
    return appStatus();
  },
  list_papers: () => papers.map((p) => ({ ...p })),
  async import_pdfs(args) {
    const paths = args.paths as string[];
    // Files named "scan…" act like scanned papers: their pages are read first.
    for (const p of paths.filter((p) => /scan/i.test(p))) {
      const file = p.split("/").pop() ?? p;
      for (let done = 0; done <= 4; done++) {
        emit("import-progress", { file, done, total: 4 });
        await wait(400);
      }
    }
    await wait(700);
    const imported = paths.map((p, i) => {
      const file = p.split("/").pop() ?? p;
      const meta = { id: `00000000000000${i}${i}`, title: file.replace(/\.pdf$/i, ""), file_name: file, added: now };
      papers.unshift({ ...meta, progress: 0, last_opened: null });
      return meta;
    });
    return { imported, failed: [] };
  },
  delete_paper(args) {
    const i = papers.findIndex((p) => p.id === args.id);
    if (i >= 0) papers.splice(i, 1);
  },
  open_pdf: () => undefined,
  open_paper(args): PaperView {
    const meta = papers.find((p) => p.id === args.id) ?? papers[0];
    const mode = (args.mode as Mode | null) ?? { kind: "full" };
    const script = buildScript(mode);
    return {
      meta, mode, mode_key: mode.kind, script,
      kinds: ["abstract", "introduction", "methods", "results", "conclusion", "references"],
      position: mode.kind === "full" ? 9 : 0,
      briefing: briefed ? { model: "Qwen3.5 4B", created: Date.now() / 1000, condensed: false } : null,
      scanned_pages: scanned ? 12 : 0,
    };
  },
  play(args) {
    const script = buildScript(args.mode as Mode);
    tracks = script.chapters.flatMap((c, ci) => c.sentences.map(() => ({ chapter: ci })));
    Object.assign(status, {
      tag: `${args.id}|${(args.mode as Mode).kind}`, index: args.index, total: tracks.length,
      playing: args.autoplay, buffering: false,
    });
    clearInterval(timer);
    timer = setInterval(tick, 2200);
    publish();
  },
  control(args) {
    if (args.action === "toggle") status.playing = !status.playing;
    if (args.action === "play") status.playing = true;
    if (args.action === "pause") status.playing = false;
    if (status.playing && status.finished) status.index = 0;
    publish();
  },
  seek(args) {
    status.index = args.index as number;
    publish();
  },
  say: () => undefined,
  get_settings: () => ({ ...settings }),
  save_settings(args) {
    settings = { ...(args.settings as Settings) };
    status.speed = settings.speed;
    publish();
    return settings;
  },
  voices: () => voices,
  get_pronunciations: () => ({ ...pronunciations }),
  save_pronunciations(args) {
    pronunciations = Object.fromEntries(
      Object.entries(args.map as Record<string, string>).filter(([k, v]) => k.trim() && v.trim()),
    );
    return { ...pronunciations };
  },
  async export_audio(args) {
    const total = 52;
    (async () => {
      for (let done = 1; done <= total; done += 3) {
        await wait(120);
        emit("export-progress", { done, total, chapter: "Introduction" });
      }
      emit("export-done", {
        output: args.path, chapters_file: "", seconds: 222, elapsed: 160, skipped: [], chapters: [],
      });
    })();
  },
  cancel_export: () => undefined,
  reveal: () => undefined,

  list_notes: () => notes.map((n) => ({ ...n })),
  add_bookmark(args) {
    return addMockNote(args, "bookmark", "");
  },
  edit_note(args) {
    const n = notes.find((x) => x.id === args.noteId);
    if (!n) throw "That note no longer exists";
    n.text = String(args.text).trim();
    return { ...n };
  },
  delete_note(args) {
    notes = notes.filter((x) => x.id !== args.noteId);
  },
  notes_markdown: () => notes.map((n) => `> ${n.quote}\n\n${n.text}`).join("\n\n"),
  export_notes: (args) => args.path,
  dictation_status: () => ({ installed: dictationInstalled, downloading: false, size: 670_576_784 }),
  async setup_dictation() {
    for (let i = 1; i <= 20; i++) {
      await wait(120);
      emit("dictation-setup", { done: (670_576_784 * i) / 20, total: 670_576_784 });
    }
    dictationInstalled = true;
  },
  start_dictation(args) {
    dictating = { ...args };
    clearInterval(levelTimer);
    levelTimer = setInterval(() => emit("dictation-level", Math.random() * 0.6), 80);
  },
  async stop_dictation() {
    clearInterval(levelTimer);
    await wait(900);
    const d = dictating;
    dictating = null;
    return d ? addMockNote(d, "dictation", "Compare this with the plain network in table two.") : null;
  },
  cancel_dictation() {
    clearInterval(levelTimer);
    dictating = null;
  },
  briefing_status: () => ({
    installed: briefingInstalled, downloading: false, size: 2_740_937_888, writing: briefingFor,
  }),
  async setup_briefing() {
    for (let i = 1; i <= 25; i++) {
      await wait(120);
      emit("briefing-setup", { done: (2_740_937_888 * i) / 25, total: 2_740_937_888 });
    }
    briefingInstalled = true;
  },
  async write_briefing(args) {
    const id = String(args.id);
    briefingFor = id;
    stopBriefing = false;
    try {
      emit("briefing-progress", { id, stage: "loading" });
      await wait(800);
      for (let done = 0; done <= 7400; done += 512) {
        if (stopBriefing) throw "Stopped";
        emit("briefing-progress", { id, stage: "reading", done: Math.min(done, 7400), total: 7400 });
        await wait(150);
      }
      for (let words = 0; words <= 420; words += 12) {
        if (stopBriefing) throw "Stopped";
        emit("briefing-progress", { id, stage: "writing", words });
        await wait(60);
      }
      briefed = true;
    } finally {
      briefingFor = null;
    }
  },
  cancel_briefing() {
    stopBriefing = true;
  },
};

let briefingInstalled = !(typeof location !== "undefined" && location.search.includes("nobriefing"));
let briefed = false;
const scanned = typeof location !== "undefined" && location.search.includes("scanned");
let briefingFor: string | null = null;
let stopBriefing = false;
const mockBriefing: typeof sample = [
  ["Overview", "abstract", [["body", "Training very deep neural networks is hard because accuracy gets worse as layers are added, which the authors call the degradation problem. They let each group of layers learn a residual on top of a shortcut connection, and train networks of up to 152 layers. An ensemble of these networks reached a 3.57% top-5 error on ImageNet and won first place in ILSVRC 2015."]]],
  ["Main ideas", "other", [
    ["body", "Instead of learning a whole mapping, stacked layers learn the difference between their input and the output they should produce. Shortcut connections carry the input forward unchanged, so extra layers can do nothing if that is best."],
    ["body", "Plain networks and residual networks of 18 to 152 layers were compared on ImageNet. Deeper plain networks had higher training error; deeper residual networks kept improving."],
  ]],
  ["Takeaways", "conclusion", [["body", "Shortcut connections remove the degradation problem, so depth can be increased without losing accuracy. The authors note that a 1,202-layer network on the small CIFAR-10 set overfits and would need stronger regularisation."]]],
];

let notes: NoteView[] = [];
let dictationInstalled = !(typeof location !== "undefined" && location.search.includes("nodictation"));
let dictating: Record<string, unknown> | null = null;
let levelTimer: ReturnType<typeof setInterval> | undefined;

function addMockNote(args: Record<string, unknown>, kind: NoteKind, text: string): NoteView {
  const script = buildScript(args.mode as Mode);
  const index = args.index as number;
  let i = 0;
  for (const ch of script.chapters) {
    for (const s of ch.sentences) {
      if (i === index) {
        const note: NoteView = {
          id: notes.reduce((m, n) => Math.max(m, n.id), 0) + 1,
          kind, created: Math.floor(Date.now() / 1000), text, quote: s.text, chapter: ch.title,
          section: ch.kind, page: s.page, mode: (args.mode as Mode).kind, index, at: index,
        };
        notes.push(note);
        return { ...note };
      }
      i++;
    }
  }
  throw "That sentence isn't in this paper";
}

export const backend: Backend = {
  async invoke<T>(command: string, args: Record<string, unknown> = {}) {
    const fn = commands[command];
    if (!fn) throw new Error(`mock: no command ${command}`);
    return (await fn(args)) as T;
  },
  async listen<T>(event: string, handler: (payload: T) => void) {
    const set = handlers.get(event) ?? new Set();
    set.add(handler as Handler);
    handlers.set(event, set);
    return () => set.delete(handler as Handler);
  },
  pickPdfs: async () => [`/Users/me/Downloads/${scanned ? "scanned-paper" : "2310.06825v1"}.pdf`],
  pickSavePath: async (name) => `/Users/me/Documents/${name}`,
  confirm: async (message) => window.confirm(message),
  onFileDrop: async () => () => {},
};
