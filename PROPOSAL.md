# Paper Radio — Proposal (working name)

Offline listening for scientific papers. Import a PDF, get its sections, listen to it read aloud,
and dictate research notes while you listen. Models download once; after that everything runs on
the device and nothing leaves it. Proposal written 2026-12-09.

> **Status (2026-12-09):** Phase 1 built on macOS — Rust core + `paperradio` CLI (see README.md).
> Architecture: **Rust core + one Svelte UI on every platform via Tauri 2**, with small native
> Kotlin/Swift plugins for audio and microphone.
>
> **Decided in phase 1:** voice = **Kokoro v1.0 fp32** (int8 was 2.5× slower on the M2);
> PDF library = **pdfium-render 0.9.6 + PDFium chromium/8125**; pronunciation via **espeak-ng**
> (default build is therefore GPL-3.0; `--no-default-features` gives a non-GPL lexicon build).
>
> **To resume in a new session:** "Read PROPOSAL.md and README.md, then plan phase 2 of Paper Radio
> (Tauri + Svelte desktop app on macOS)."

The value isn't "PDF to speech" — any reader app does that. It's turning a dense two-column paper,
full of citations, equations and figures, into something you can actually follow by ear.

---

## Features

### 1. Import and understand the paper
- **Open from anywhere:** share a PDF from email, Drive or the browser, or pick a file.
- **Detect sections automatically:** Abstract, Introduction, Methods, Results, Discussion,
  References — from the PDF's bookmarks when present, otherwise from font size and position.
- **Correct reading order:** handle two-column layouts; skip running headers, footers, page numbers.
- **Scanned papers:** fall back to OCR (PaddleOCR) for image-only PDFs.

### 2. Cleanup for listening (the main feature)
- Remove or soften citations like `[12]` and `(Smith et al., 2020)` — setting to keep them.
- Expand abbreviations: "Fig. 3" → "Figure 3", "e.g." → "for example", "et al." → "and colleagues".
- Join words hyphenated across line breaks.
- Heavy math → "equation skipped". Tables → "Table 2, see the caption", then read the caption.
- **Acronym memory:** "convolutional neural network (CNN)" teaches it to say "C N N" for the rest
  of the paper.
- **Pronunciation list:** fix a word once ("Saccharomyces", "CRISPR") and it's right in every paper.

### 3. Listening modes
- **Skim (~5 min):** abstract, last paragraph of the intro, figure captions, conclusion.
- **Full:** whole paper, references skipped.
- **Pick sections:** e.g. only Methods and Results.
- Every section is a **chapter** you can jump between.

### 4. Player
- Background playback with lock-screen, Bluetooth and headphone controls.
- Speed 0.75×–2×. Skip by sentence or by section.
- Remembers where you stopped in each paper.
- **Follow-along view:** highlights the sentence being read.
- **Export to audio** (M4A with chapters) for any podcast app.

### 5. Research notes ⭐
- While listening, **tap to bookmark** a sentence, or **hold to dictate a thought** — transcribed
  offline with the same Parakeet/Whisper models as Talk to Me (run through the Rust core here).
- Each note is anchored to the exact sentence (and section) it was made on; tapping a note jumps
  playback back there.
- **Export notes as Markdown** with paper title, authors, section and the quoted sentence — ready
  to paste into a literature review.

### 6. Summaries (later phase)
- **Extractive summaries first:** pick the key sentences of each section. Fast, never invents
  anything.
- **On-device AI summaries second:** a small instruct model (e.g. Gemma 3 1B or Qwen 3 1.7B — check
  what's current). Always labelled "AI summary" and linked back to the source text; small models can
  misstate scientific details, so they never replace the original.
- **Stretch — two-voice "podcast":** an AI rewrites a section as a host/guest conversation.
  Impressive, but the least certain quality of anything here.

---

## Architecture: Rust core + Svelte everywhere (Tauri 2)

One app, one UI, five platforms: Windows, Linux, macOS, Android, iPhone.

```
 ┌───────────────────────────────────────────────────────────────────────┐
 │  Svelte UI (one codebase) — runs in the platform web view             │
 │  library · chapters · player controls · follow-along text · notes     │
 └───────────────────────────────────────────────────────────────────────┘
                 │ Tauri commands + events (invoke / listen)
 ┌───────────────────────────────────────────────────────────────────────┐
 │  Rust core crate                                                      │
 │  PDF → text + reading order → cleanup → sections → sentences          │
 │  TTS (Kokoro/Piper) + ASR (Parakeet/Whisper) via sherpa-onnx          │
 │  notes + Markdown export · JSON storage · model download + SHA-256    │
 └───────────────────────────────────────────────────────────────────────┘
        │                         │                          │
 ┌──────────────┐   ┌───────────────────────────┐   ┌───────────────────────────┐
 │ Desktop      │   │ Android plugin (Kotlin)   │   │ iOS plugin (Swift)        │
 │ audio in Rust│   │ Media3 player +           │   │ AVAudioSession + Now      │
 │ (rodio/cpal) │   │ MediaSession, foreground  │   │ Playing / remote commands,│
 │ + media keys │   │ service, AudioRecord mic, │   │ AVAudioEngine mic,        │
 │ (souvlaki)   │   │ "Open with"/share intent  │   │ share extension (later)   │
 └──────────────┘   └───────────────────────────┘   └───────────────────────────┘
 ┌──────────────┐
 │ paperradio   │  CLI binary on the same core — first deliverable
 └──────────────┘
```

| Layer | Tech | Responsibilities |
|---|---|---|
| **UI** | Svelte 5 + SvelteKit (static/SPA mode, as Tauri recommends) | Every screen, on every platform. No business logic. |
| **App shell** | Tauri 2 | Windows/Linux/macOS desktop + Android + iOS builds; bridges UI ↔ Rust |
| **Core** | Rust | PDF text + reading order, cleanup, sections, sentences, acronyms + pronunciations, listening modes, notes + Markdown export, JSON storage, model download + SHA-256, TTS + ASR via sherpa-onnx |
| **Native plugins** | Kotlin (Android), Swift (iOS) | Only what a web view can't do: background audio + lock-screen controls, mic capture, receiving PDFs shared from other apps |
| **CLI** | Rust | `paperradio` terminal tool on the same core |

**UniFFI is no longer needed** — Tauri calls the Rust core directly on every platform, and native
plugins talk to Rust through Tauri's plugin API.

### Rules

- **Never play audio from the web page.** Web-view audio stops when the phone locks or the app goes
  to the background. Rust renders speech (PCM chunks); the native player plays it:
  - Android: Kotlin plugin with Media3 in a `MediaSessionService` (foreground service).
  - iOS: Swift plugin with `AVAudioSession` (playback category) + Now Playing / remote commands.
  - Desktop: Rust plays directly (rodio/cpal); media keys via souvlaki (Windows SMTC, macOS, MPRIS).
  - The player reports position as events → UI highlights the current sentence.
- **Mic for notes is native too:** Kotlin `AudioRecord` / Swift `AVAudioEngine` / cpal on desktop,
  16 kHz mono PCM passed to the Rust ASR.
- **UI stays thin.** Anything testable without a screen lives in the core and is unit-tested with
  `cargo test`; Svelte logic tested with Vitest.
- **All ML goes through the Rust core** on every platform. No sherpa-onnx AAR or iOS framework
  bundled separately.

### Key libraries (pin exact versions when building starts)

- **Tauri 2** (desktop + mobile) and its official plugins: dialog (file picker), fs.
- **Svelte 5 + SvelteKit** with the static adapter.
- **sherpa-onnx official Rust API** — confirmed 2026-12-09 it has examples for Kokoro TTS, Parakeet
  ASR, keyword spotting and punctuation (`rust-api-examples/` in the sherpa-onnx repo).
- **pdfium-render** for PDF text with character positions; prebuilt PDFium binaries per platform
  (including Android and iOS). Two-column reading-order logic is written in the core.
- **rodio / cpal** (desktop audio), **souvlaki** (desktop media keys).
- **Media3** (Android player), **AVFoundation / MediaPlayer** (iOS).

### Trade-offs accepted

- **Less native look and feel** — same design everywhere, rendered in a web view.
- **Tauri mobile is younger** than native Android/iOS tooling; fewer ready-made plugins, so audio,
  mic and share-receiving are custom plugins.
- **Cross-compiling native libraries** (sherpa-onnx, ONNX Runtime, PDFium) for Android and iOS is the
  main build risk — confirm early that the sherpa-onnx Rust crate builds for
  `aarch64-linux-android` and `aarch64-apple-ios`; fallback is linking sherpa-onnx's prebuilt
  mobile libraries through its C API.
- **iPhone and Mac builds need a Mac with Xcode.** Without the $99/yr Apple developer account, an
  app installed on your own iPhone must be reinstalled every 7 days.
- **Receiving shared PDFs on iOS** needs a share extension — deferred; the file picker works first.

Why it's worth it: one UI and one tested core across five platforms, while still writing real
Kotlin and Swift where it matters (audio, mic). Portfolio shows Rust, Tauri, Svelte, mobile plugins
and on-device ML.

### Talk to Me stays separate

Talk to Me remains plain Kotlin + Jetpack Compose with the sherpa-onnx AAR, as in
`../talktome/PROPOSAL.md`. That project covers native Android UI; Paper Radio covers the
cross-platform side.

---

## Models (one-time download, then offline)

| Purpose | Model | Rough size |
|---|---|---|
| Voice | Kokoro (natural) or Piper (lighter), via sherpa-onnx | ~60–350 MB |
| Dictated notes | Parakeet TDT 0.6b v3 int8 or Whisper small int8 (same as Talk to Me) | 375–671 MB |
| Scanned PDFs | PaddleOCR (PP-OCR) ONNX | ~15 MB |
| Summaries (phase 6) | Small LLM | ~0.7–1.5 GB, optional |

Downloaded by the Rust core (resumable HTTP range requests, size + SHA-256 check). On iOS the app
must stay open during the download unless a background-download plugin is added later. Exact
versions, URLs and hashes to be pinned when building starts (`../talktome/PROPOSAL.md` has the ASR
ones already checked).

## Storage — no database

Each paper is a folder of plain files, read and written only by the Rust core:

```
papers/<paper-id>/
  source.pdf
  text.json        extracted + cleaned sentences, with page/position
  sections.json    detected sections and chapter boundaries
  notes.json       bookmarks and dictated notes, anchored to sentence ids
  state.json       last position, speed, listening mode
pronunciations.json  (global)
```

---

## Build order

1. **Rust core + CLI** (Windows laptop): PDF extraction, reading order, cleanup, sections, listening
   modes, Kokoro/Piper TTS to an audio file.
   e.g. `paperradio read paper.pdf --mode skim --out paper.m4a`.
   Test reading order on ~10 of your own papers before any UI work.
2. **Tauri desktop app with the Svelte UI** (Windows): library, import, chapters, player (Rust
   audio), speed, resume, follow-along highlight. Fastest loop for building the UI.
3. **Android build of the same app:** first a "hello Rust" build to prove cross-compiling sherpa-onnx
   + PDFium works, then the Kotlin player plugin (Media3, background playback, lock-screen controls)
   and the "Open with" intent for PDFs.
4. **Research notes:** mic plugin (Kotlin) / cpal (desktop), ASR in the core, bookmarks, Markdown
   export.
5. **iPhone + Mac builds** (needs a Mac): Swift player + mic plugins; share extension later.
6. **Summaries:** extractive → AI summaries → two-voice mode.

## The hard parts

- **Reading order in two-column PDFs** — biggest risk; that's why the CLI comes first.
- **Cross-compiling** sherpa-onnx + ONNX Runtime + PDFium for Android/iOS — proven with a trivial
  build at the start of phase 3, before porting features.
- **Background audio on mobile** — must be native (plugins), never web audio.
- **Math-heavy papers** will always sound rough.
- **Voice speed** — Kokoro must generate faster than it plays on a phone; generate a few sentences
  ahead.
- **Small AI models** are slow on long text and can misstate details — hence last.

---

## Open decisions

1. ~~Voice~~ — decided: Kokoro v1.0 fp32 (Piper kept as a lighter option).
2. ~~PDF library~~ — decided: pdfium-render; keep testing on your own papers.
3. License for the open-source release: **GPL-3.0** (keeps espeak-ng, best pronunciation of
   jargon) or **MIT/Apache-2.0** (lexicon-only build; unknown words may be skipped)?
4. App name.
