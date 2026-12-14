# Paper Radio

Listen to scientific papers, fully offline. Paper Radio reads a PDF, works out
its sections and reading order (two-column layouts included), cleans the text
for listening, and reads it aloud with an on-device voice.

The first run downloads PDFium and a voice model, each pinned and SHA-256
checked. After that, nothing leaves your computer.

This is phase 1: the Rust core and the `paperradio` command-line tool. The
plan for the desktop and mobile apps is in [PROPOSAL.md](PROPOSAL.md).

## Quick start (macOS, Apple Silicon)

```bash
cargo build --release
./target/release/paperradio setup              # one time: ~358 MB download
./target/release/paperradio inspect paper.pdf  # check sections were found
./target/release/paperradio text paper.pdf --mode skim
./target/release/paperradio play paper.pdf --mode skim
./target/release/paperradio read paper.pdf --out paper.m4a
```

## Commands

| Command | What it does |
|---|---|
| `setup [--voice kokoro\|piper\|all\|dictation\|briefing]` | Download and verify PDFium and voices; `dictation` gets the speech-to-text model for notes (671 MB), `briefing` the model that writes summaries (2.7 GB) |
| `voices` | List the 28 English Kokoro voices |
| `say "text" [--out f.wav]` | Speak a line, to test a voice or pronunciation |
| `inspect paper.pdf [--lines]` | Show title, sections and paragraphs; `--lines` prints every line in reading order |
| `brief paper.pdf [--again]` | Print the paper's AI briefing, writing it first if needed (a few minutes, once) |
| `text paper.pdf` | Print exactly what would be read |
| `read paper.pdf --out f.m4a` | Write audio (`.wav`, or `.m4a` on macOS) plus `f.chapters.txt` |
| `play paper.pdf` | Play aloud, printing each sentence as it's spoken |
| `transcribe note.wav` | Turn a recording into text with the dictation model |

Listening options (`text`, `read`, `play`):

- `--mode full`: the whole paper, without front matter, contents,
  references, acknowledgements, funding and other statements, and
  appendices. This is the default.
- `--mode summary`: an AI briefing of the whole paper, in the style of
  NotebookLM's briefing documents: an overview, the main ideas with their key
  results, and the takeaways, about three minutes of listening. It's written
  on the device by Qwen3.5 4B (llama.cpp, Metal) from the cleaned paper
  text, told to use only what the paper says, and saved with the paper.
  Very long papers (theses) are shortened to fit the model first: the
  abstract, introduction and conclusion stay whole, other paragraphs keep
  their first sentences. Like any summary from a language model it can get
  details wrong. Needs `setup --voice briefing`.
- `--mode skim`: the abstract, the last paragraph of the introduction, the
  main-text figure and table captions, and the conclusion (or the end of the
  discussion).
- `--mode sections --sections methods,results`: only the sections you name.
  The kinds are abstract, introduction, background, methods, results,
  discussion, conclusion, references, acknowledgements, appendix and other.
- `--keep-citations`: keep `[12]` and `(Smith et al., 2020)` in the text.

Voice options (`say`, `read`, `play`):

- `--engine kokoro|piper`
- `--voice af_heart`: see `paperradio voices`.
- `--speed 0.5–2.0`

## Fixing pronunciations

Create `pronunciations.json` in the data folder, which on macOS is
`~/Library/Application Support/PaperRadio/`:

```json
{ "CRISPR": "crisper", "Saccharomyces": "sack-uh-ro-MY-sees" }
```

Entries match whole words and ignore case. Test them with
`paperradio say "CRISPR in Saccharomyces"`.

## What the cleanup does

- Reading order for two-column pages, with full-width titles and figures
  splitting the columns into bands.
- Removes running headers and footers, page numbers, arXiv side stamps,
  footnotes, and text inside figures and tables.
- Rejoins words hyphenated at line ends, and paragraphs split across columns
  or pages.
- Removes citations. Narrative ones like "Smith et al. (2020)" keep the
  names.
- Expands abbreviations: "Fig. 3" becomes "Figure 3", "e.g." becomes "for
  example", "p < 0.05" becomes "p less than 0.05", and "~5%" becomes "about 5
  percent".
- Replaces URLs with "a link".
- Says "Equation skipped." for display maths, and skips numeric tables.
- Spells short acronyms letter by letter ("CNN" becomes "C N N") but keeps
  pronounceable ones ("BERT"). It also learns long forms from definitions
  like "convolutional neural network (CNN)".
- Moves figure and table captions to the end of their section, so they don't
  interrupt sentences.

## Scanned papers

A scanned PDF's pages are images with no text in them. On a Mac, Paper Radio
reads them with the text recognition built into macOS (Vision): offline, with
nothing to download. It takes a second or two per page when the paper is
added. Sections, cleanup and listening modes then work as for any other paper.
Headings are found from their numbering and from how dark they are printed,
since a scan has no font information. Expect the odd misread word. Other
platforms can't read scanned pages yet.

## Notes while listening (desktop app)

- **Bookmark** the sentence you're hearing: press `B` or the bookmark button.
  Press it again on the same sentence to remove a plain bookmark.
- **Dictate a thought**: hold `D` or the microphone button and talk; let go
  to save. A quick tap on the button starts recording, a second tap stops.
  `Esc` throws the recording away. Playback pauses while you talk and
  resumes after. Speech is turned into text on the Mac with Parakeet v3; the
  first time, the app offers the one-time 671 MB download.
- The **Notes** tab lists notes in reading order. Click a quote to hear it
  again (in any listening mode that includes that sentence), click the text
  to fix a transcription, and save or copy everything as Markdown, grouped
  by chapter with page numbers.

## Media keys and Now Playing (desktop app)

The Mac's play/pause, next and previous keys control Paper Radio, as do the
same buttons in Control Center, on AirPods and on other headphones. Next and
previous jump by chapter, like the chapter buttons in the player bar. Control
Center's Now Playing shows the paper's title, the section being read and the
listening mode.

## Data folder

```text
~/Library/Application Support/PaperRadio/     (override with --data-dir or $PAPERRADIO_HOME)
  models/pdfium/                 PDFium chromium/8125
  models/kokoro/                 Kokoro v1.0 (fp32)
  models/piper-lessac/           Piper en_US lessac medium (optional)
  models/parakeet-v3-*/          Parakeet TDT 0.6b v3 int8, for dictated notes (optional)
  models/qwen3.5-4b/             Qwen3.5 4B Q4_K_M, for AI briefings (optional)
  papers/<id>/source.pdf         a copy of each paper
  papers/<id>/sections.json      detected sections and paragraphs
  papers/<id>/notes.json         bookmarks and dictated notes
  papers/<id>/briefing.json      the AI briefing, once written
  pronunciations.json            your fixes (optional)
```

## Tests

```bash
cargo test                  # unit tests, no models needed
cargo test -- --ignored     # real PDFium and Kokoro (after `paperradio setup`)
```

## Speed

Measured on an Apple M2 with 4 threads:

| Voice | Speed |
|---|---|
| Kokoro v1.0 fp32 (default) | 0.54× real time |
| Kokoro v1.0 int8 | 1.38× real time (too slow for live playback, so not used) |
| Piper lessac medium int8 | 0.26× real time |

Writing an AI briefing of a 5,000-word paper takes about 2½ minutes:
about 25 s to load the model, 70 s to read the paper and 70 s to write.

You can tune this with `PAPERRADIO_TTS_THREADS`. CoreML isn't available in
the prebuilt sherpa-onnx 2.0.3 libraries.

## Licensing

Paper Radio is free software under the **GNU General Public License v3.0 or
later**; see [LICENSE](LICENSE). It uses espeak-ng (GPL-3.0), through the
`piper-phonemize` crate, to turn any word into phonemes, which scientific
vocabulary needs.

A build made with `--no-default-features` leaves espeak-ng out and uses the
word list that ships with the Kokoro model instead. It's smaller, but words
missing from the list may be skipped.

Third-party parts: sherpa-onnx and Kokoro are Apache-2.0, PDFium is
BSD-3-Clause, the Parakeet v3 dictation model is CC-BY-4.0 (NVIDIA),
llama.cpp is MIT, and the Qwen3.5 4B briefing model is Apache-2.0 (Alibaba
Qwen; GGUF conversion by Unsloth).

## Pinned versions

- Rust 1.100.1
- sherpa-onnx 2.0.3
- piper-phonemize 1.6.1
- pdfium-render 0.9.6, with PDFium chromium/8125
- Kokoro: `kokoro-multi-lang-v1_0` (SHA-256 `60703707…`)
- Piper: `vits-piper-en_US-lessac-medium-int8`
- llama-cpp-2 0.1.161 (builds llama.cpp; needs `cmake`)
- Qwen3.5 4B: `unsloth/Qwen3.5-4B-GGUF`, `Qwen3.5-4B-Q4_K_M.gguf` at commit
  `720bb031` (SHA-256 `00fe7986…`)

The URLs and full hashes are in `crates/core/src/models.rs`.
