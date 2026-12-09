//! Live playback: speech is generated a few sentences ahead on one thread
//! and played on another, so seeking, pausing and speed changes are instant
//! to the listener and the UI only ever sends commands and reads events.
//!
//! [`Controller`] holds all the decisions and is driven step by step in
//! tests; [`Player`] runs it on threads. [`RodioOut`] (feature `playback`)
//! is the desktop sound output.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::Result;
use serde::Serialize;

use crate::audio::{CHAPTER_PAUSE, SENTENCE_PAUSE, silence};
use crate::script::Script;
use crate::tts::{Speaker, VoiceModel};

/// Sentences generated ahead of the one playing.
pub const AHEAD: usize = 3;
/// Clips handed to the sound output at once.
pub const QUEUED: usize = 2;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Track {
    pub sentence_id: usize,
    pub chapter: usize,
    pub text: String,
    /// First sentence of a chapter: gets a longer pause before it.
    pub chapter_start: bool,
}

/// Flattens a script into the list of sentences the player walks through.
pub fn tracks(script: &Script) -> Vec<Track> {
    let mut out = vec![];
    for (c, chapter) in script.chapters.iter().enumerate() {
        for (i, s) in chapter.sentences.iter().enumerate() {
            out.push(Track {
                sentence_id: s.id,
                chapter: c,
                text: s.text.clone(),
                chapter_start: i == 0,
            });
        }
    }
    out
}

/// A sound output that plays clips in order.
pub trait AudioOut {
    fn append(&mut self, samples: Vec<f32>, sample_rate: u32);
    /// Clips appended and not yet finished, including the one playing.
    fn queued(&self) -> usize;
    fn set_paused(&mut self, paused: bool);
    /// Drops every queued clip and keeps the paused state.
    fn clear(&mut self);
}

#[derive(Clone, Debug)]
pub enum Command {
    /// Replace what's loaded. `tag` comes back in every status (the app
    /// uses "<paper id>|<mode key>").
    Load {
        tag: String,
        tracks: Vec<Track>,
        start: usize,
        play: bool,
    },
    Play,
    Pause,
    Toggle,
    /// Jump to a track index.
    Seek(usize),
    SetSpeed(f32),
    SetVoice(VoiceModel),
    /// Unload everything.
    Stop,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Status {
    pub tag: Option<String>,
    /// Track playing (or about to play); equals `total` when finished.
    pub index: usize,
    pub total: usize,
    pub sentence_id: Option<usize>,
    pub chapter: Option<usize>,
    pub playing: bool,
    /// Playing, but waiting for speech to be generated.
    pub buffering: bool,
    pub finished: bool,
    pub speed: f32,
}

#[derive(Clone, Debug)]
pub enum Event {
    Status(Status),
    Error(String),
}

/// A sentence for the speech thread to generate.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub generation: u64,
    pub index: usize,
    pub text: String,
    pub speed: f32,
    /// Seconds of silence before and after the speech.
    pub lead: f32,
    pub tail: f32,
}

#[derive(Clone, Debug)]
pub struct Clip {
    pub generation: u64,
    pub index: usize,
    pub samples: Vec<f32>,
    pub sample_rate: u32,
}

/// Turns a request into a clip. A sentence the voice can't say becomes a
/// short silence so playback carries on.
pub fn render_request(speaker: &dyn Speaker, req: &Request) -> (Clip, Option<String>) {
    let rate = speaker.sample_rate();
    let (speech, error) = match speaker.speak(&req.text, req.speed) {
        Ok(s) => (s, None),
        Err(e) => (
            vec![],
            Some(format!("couldn't say sentence {}: {e}", req.index)),
        ),
    };
    let mut samples = silence(req.lead, rate);
    samples.extend(speech);
    samples.extend(silence(req.tail, rate));
    let clip = Clip {
        generation: req.generation,
        index: req.index,
        samples,
        sample_rate: rate,
    };
    (clip, error)
}

pub struct Controller<O: AudioOut> {
    out: O,
    tag: Option<String>,
    tracks: Vec<Track>,
    /// Bumped on every jump; clips from older generations are dropped.
    generation: u64,
    speed: f32,
    playing: bool,
    /// Track indices handed to `out`, oldest first.
    queued: VecDeque<usize>,
    /// Generated clips waiting for their turn.
    ready: BTreeMap<usize, Clip>,
    next_append: usize,
    next_request: usize,
    last: Option<Status>,
}

impl<O: AudioOut> Controller<O> {
    pub fn new(mut out: O, speed: f32) -> Self {
        out.set_paused(true);
        Self {
            out,
            tag: None,
            tracks: vec![],
            generation: 0,
            speed,
            playing: false,
            queued: VecDeque::new(),
            ready: BTreeMap::new(),
            next_append: 0,
            next_request: 0,
            last: None,
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    #[cfg(test)]
    pub fn out_mut(&mut self) -> &mut O {
        &mut self.out
    }

    /// The track playing, or the next to play.
    pub fn cursor(&self) -> usize {
        self.queued.front().copied().unwrap_or(self.next_append)
    }

    fn finished(&self) -> bool {
        !self.tracks.is_empty() && self.cursor() >= self.tracks.len()
    }

    pub fn handle(&mut self, cmd: Command) {
        match cmd {
            Command::Load {
                tag,
                tracks,
                start,
                play,
            } => {
                self.tag = Some(tag);
                self.tracks = tracks;
                self.jump(start);
                self.set_playing(play);
            }
            Command::Play => {
                if self.finished() {
                    self.jump(0);
                }
                self.set_playing(!self.tracks.is_empty());
            }
            Command::Pause => self.set_playing(false),
            Command::Toggle => {
                if self.playing {
                    self.set_playing(false);
                } else {
                    self.handle(Command::Play);
                }
            }
            Command::Seek(index) => self.jump(index),
            Command::SetSpeed(speed) => {
                self.speed = speed.clamp(0.5, 2.0);
                self.restart();
            }
            // The voice itself is swapped by the speech thread; here we
            // only regenerate from the current sentence.
            Command::SetVoice(_) => self.restart(),
            Command::Stop => {
                self.tag = None;
                self.tracks.clear();
                self.jump(0);
                self.set_playing(false);
            }
        }
    }

    /// Regenerates from the current sentence (after a speed or voice change).
    pub fn restart(&mut self) {
        let at = self.cursor().min(self.tracks.len().saturating_sub(1));
        self.jump(at);
    }

    fn jump(&mut self, index: usize) {
        self.generation += 1;
        self.out.clear();
        self.queued.clear();
        self.ready.clear();
        let index = index.min(self.tracks.len());
        self.next_append = index;
        self.next_request = index;
    }

    fn set_playing(&mut self, playing: bool) {
        self.playing = playing;
        self.out.set_paused(!playing);
    }

    /// Stops after a voice error so we don't play through silence.
    pub fn fail(&mut self) {
        self.set_playing(false);
        self.restart();
    }

    pub fn deliver(&mut self, clip: Clip) {
        if clip.generation == self.generation && clip.index >= self.next_append {
            self.ready.insert(clip.index, clip);
        }
    }

    /// Notes finished clips, hands ready clips to the output in order, and
    /// returns the sentences to generate next.
    pub fn pump(&mut self) -> Vec<Request> {
        let finished = self.queued.len().saturating_sub(self.out.queued());
        for _ in 0..finished {
            self.queued.pop_front();
        }
        while self.queued.len() < QUEUED {
            let Some(clip) = self.ready.remove(&self.next_append) else {
                break;
            };
            self.out.append(clip.samples, clip.sample_rate);
            self.queued.push_back(self.next_append);
            self.next_append += 1;
        }
        if self.playing && self.finished() {
            self.set_playing(false);
        }
        let limit = (self.cursor() + AHEAD).min(self.tracks.len());
        let mut requests = vec![];
        while self.next_request < limit {
            requests.push(self.request(self.next_request));
            self.next_request += 1;
        }
        requests
    }

    fn request(&self, index: usize) -> Request {
        let track = &self.tracks[index];
        Request {
            generation: self.generation,
            index,
            text: track.text.clone(),
            speed: self.speed,
            lead: if track.chapter_start && index > 0 {
                CHAPTER_PAUSE
            } else {
                0.0
            },
            tail: SENTENCE_PAUSE / self.speed,
        }
    }

    pub fn status(&self) -> Status {
        let index = self.cursor();
        let track = self.tracks.get(index);
        Status {
            tag: self.tag.clone(),
            index,
            total: self.tracks.len(),
            sentence_id: track.map(|t| t.sentence_id),
            chapter: track.map(|t| t.chapter),
            playing: self.playing,
            buffering: self.playing && self.queued.is_empty() && !self.finished(),
            finished: self.finished(),
            speed: self.speed,
        }
    }

    /// The status, if it changed since the last call.
    pub fn changed_status(&mut self) -> Option<Status> {
        let now = self.status();
        if self.last.as_ref() == Some(&now) {
            return None;
        }
        self.last = Some(now.clone());
        Some(now)
    }
}

// ---------------------------------------------------------------- threads

/// Loads a voice for the speech thread.
pub type Loader = Box<dyn Fn(&VoiceModel) -> Result<Box<dyn Speaker>> + Send>;

enum Msg {
    Command(Command),
    Clip(Clip),
    VoiceError(String),
    Quit,
}

enum Work {
    Voice(VoiceModel),
    Speak(Request),
}

/// Handle to the playback threads. Dropping it stops playback.
pub struct Player {
    tx: mpsc::Sender<Msg>,
    thread: Option<JoinHandle<()>>,
}

impl Player {
    /// Starts the playback threads. `make_out` runs on the playback thread
    /// (sound devices often can't move between threads). Load a voice with
    /// `Command::SetVoice` before playing.
    pub fn spawn<O, F, E>(make_out: F, loader: Loader, speed: f32, on_event: E) -> Player
    where
        O: AudioOut + 'static,
        F: FnOnce() -> Result<O> + Send + 'static,
        E: Fn(Event) + Send + 'static,
    {
        let (tx, rx) = mpsc::channel::<Msg>();
        let back = tx.clone();
        let thread = std::thread::Builder::new()
            .name("paperradio-player".into())
            .spawn(move || {
                let out = match make_out() {
                    Ok(out) => out,
                    Err(e) => {
                        on_event(Event::Error(format!("no sound output: {e:#}")));
                        return;
                    }
                };
                run(Controller::new(out, speed), rx, back, loader, on_event);
            })
            .expect("spawn player thread");
        Player {
            tx,
            thread: Some(thread),
        }
    }

    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(Msg::Command(cmd));
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run<O: AudioOut>(
    mut ctl: Controller<O>,
    rx: mpsc::Receiver<Msg>,
    back: mpsc::Sender<Msg>,
    loader: Loader,
    on_event: impl Fn(Event),
) {
    let current = Arc::new(AtomicU64::new(ctl.generation()));
    let (work_tx, work_rx) = mpsc::channel::<Work>();
    let speech = {
        let current = current.clone();
        std::thread::Builder::new()
            .name("paperradio-speech".into())
            .spawn(move || speech_thread(work_rx, back, loader, current))
            .expect("spawn speech thread")
    };

    let handle = |msg: Msg, ctl: &mut Controller<O>| -> bool {
        match msg {
            Msg::Command(cmd) => {
                if let Command::SetVoice(model) = &cmd {
                    let _ = work_tx.send(Work::Voice(model.clone()));
                }
                ctl.handle(cmd);
            }
            Msg::Clip(clip) => ctl.deliver(clip),
            Msg::VoiceError(e) => {
                ctl.fail();
                on_event(Event::Error(e));
            }
            Msg::Quit => return false,
        }
        true
    };

    'outer: loop {
        match rx.recv_timeout(Duration::from_millis(40)) {
            Ok(msg) => {
                if !handle(msg, &mut ctl) {
                    break;
                }
                while let Ok(msg) = rx.try_recv() {
                    if !handle(msg, &mut ctl) {
                        break 'outer;
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        current.store(ctl.generation(), Ordering::SeqCst);
        for req in ctl.pump() {
            let _ = work_tx.send(Work::Speak(req));
        }
        if let Some(status) = ctl.changed_status() {
            on_event(Event::Status(status));
        }
    }
    drop(work_tx);
    let _ = speech.join();
}

fn speech_thread(
    rx: mpsc::Receiver<Work>,
    back: mpsc::Sender<Msg>,
    loader: Loader,
    current: Arc<AtomicU64>,
) {
    let mut speaker: Option<Box<dyn Speaker>> = None;
    while let Ok(work) = rx.recv() {
        match work {
            Work::Voice(model) => {
                speaker = None;
                match loader(&model) {
                    Ok(s) => speaker = Some(s),
                    Err(e) => {
                        let _ =
                            back.send(Msg::VoiceError(format!("couldn't load the voice: {e:#}")));
                    }
                }
            }
            Work::Speak(req) => {
                // Skip work made stale by a seek or speed change.
                if req.generation != current.load(Ordering::SeqCst) {
                    continue;
                }
                let Some(speaker) = speaker.as_deref() else {
                    continue;
                };
                let (clip, error) = render_request(speaker, &req);
                if let Some(e) = error {
                    eprintln!("{e}");
                }
                if back.send(Msg::Clip(clip)).is_err() {
                    return;
                }
            }
        }
    }
}

// ------------------------------------------------------------ rodio output

#[cfg(feature = "playback")]
pub use rodio_out::RodioOut;

#[cfg(feature = "playback")]
mod rodio_out {
    use std::num::NonZero;

    use anyhow::{Context, Result};

    use super::AudioOut;

    /// The default sound device, through rodio.
    pub struct RodioOut {
        sink: rodio::MixerDeviceSink,
        player: rodio::Player,
        paused: bool,
    }

    impl RodioOut {
        pub fn open() -> Result<Self> {
            let mut sink = rodio::DeviceSinkBuilder::open_default_sink()
                .context("opening the sound output")?;
            sink.log_on_drop(false);
            let player = rodio::Player::connect_new(sink.mixer());
            player.pause();
            Ok(Self {
                sink,
                player,
                paused: true,
            })
        }
    }

    impl AudioOut for RodioOut {
        fn append(&mut self, samples: Vec<f32>, sample_rate: u32) {
            let Some(rate) = NonZero::new(sample_rate) else {
                return;
            };
            self.player.append(rodio::buffer::SamplesBuffer::new(
                NonZero::new(1u16).unwrap(),
                rate,
                samples,
            ));
        }

        fn queued(&self) -> usize {
            self.player.len()
        }

        fn set_paused(&mut self, paused: bool) {
            self.paused = paused;
            if paused {
                self.player.pause();
            } else {
                self.player.play();
            }
        }

        fn clear(&mut self) {
            // A fresh player is instant; `Player::clear` waits for the
            // audio thread.
            self.player.stop();
            self.player = rodio::Player::connect_new(self.sink.mixer());
            self.set_paused(self.paused);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::tests::{FakeSpeaker, script};

    #[derive(Default)]
    struct FakeOut {
        clips: VecDeque<usize>,
        paused: bool,
        cleared: usize,
    }

    impl FakeOut {
        fn finish_one(&mut self) {
            self.clips.pop_front();
        }
    }

    impl AudioOut for FakeOut {
        fn append(&mut self, samples: Vec<f32>, _rate: u32) {
            self.clips.push_back(samples.len());
        }
        fn queued(&self) -> usize {
            self.clips.len()
        }
        fn set_paused(&mut self, paused: bool) {
            self.paused = paused;
        }
        fn clear(&mut self) {
            self.clips.clear();
            self.cleared += 1;
        }
    }

    fn loaded(start: usize) -> Controller<FakeOut> {
        let s = script(&[("Intro", &["a", "bb", "ccc"]), ("Methods", &["dddd", "e"])]);
        let mut c = Controller::new(FakeOut::default(), 1.0);
        c.handle(Command::Load {
            tag: "p|full".into(),
            tracks: tracks(&s),
            start,
            play: true,
        });
        c
    }

    /// Generates every requested sentence immediately.
    fn step(c: &mut Controller<FakeOut>) -> Vec<usize> {
        let reqs = c.pump();
        let indices = reqs.iter().map(|r| r.index).collect();
        for r in reqs {
            c.deliver(render_request(&FakeSpeaker, &r).0);
        }
        c.pump();
        indices
    }

    #[test]
    fn flattens_scripts_into_tracks() {
        let s = script(&[("Intro", &["a", "b"]), ("Methods", &["c"])]);
        let t = tracks(&s);
        assert_eq!(t.len(), 3);
        assert!(t[0].chapter_start && !t[1].chapter_start && t[2].chapter_start);
        assert_eq!((t[2].chapter, t[2].sentence_id), (1, 2));
    }

    #[test]
    fn plays_through_to_the_end() {
        let mut c = loaded(0);
        assert!(c.status().buffering, "nothing generated yet");
        assert_eq!(step(&mut c), [0, 1, 2], "generates a few ahead");
        assert_eq!(c.out_mut().clips.len(), QUEUED);
        let s = c.status();
        assert!(s.playing && !s.buffering && !c.out_mut().paused);
        assert_eq!((s.index, s.chapter), (0, Some(0)));

        c.out_mut().finish_one();
        assert_eq!(step(&mut c), [3], "keeps AHEAD sentences generated");
        assert_eq!(c.status().index, 1);

        for _ in 0..4 {
            c.out_mut().finish_one();
            step(&mut c);
        }
        let s = c.status();
        assert!(s.finished && !s.playing);
        assert_eq!(s.index, 5);
        assert!(c.out_mut().paused);

        c.handle(Command::Play);
        assert_eq!(c.status().index, 0, "play after the end starts over");
        assert!(c.status().playing);
    }

    #[test]
    fn seeking_drops_stale_speech() {
        let mut c = loaded(0);
        let old = c.pump();
        c.handle(Command::Seek(3));
        assert_eq!(
            c.out_mut().cleared,
            2,
            "load and seek each clear the output"
        );
        for r in old {
            c.deliver(render_request(&FakeSpeaker, &r).0);
        }
        assert_eq!(step(&mut c), [3, 4]);
        let s = c.status();
        assert_eq!((s.index, s.chapter, s.sentence_id), (3, Some(1), Some(3)));
        // Only the new clips reached the output: "dddd" with its chapter pause.
        assert_eq!(c.out_mut().clips[0], 90 + 4 + 25);
    }

    #[test]
    fn speed_change_regenerates_from_the_current_sentence() {
        let mut c = loaded(0);
        step(&mut c);
        c.out_mut().finish_one();
        step(&mut c);
        c.handle(Command::SetSpeed(2.0));
        let reqs = c.pump();
        assert_eq!(reqs[0].index, 1);
        assert!(reqs.iter().all(|r| r.speed == 2.0));
        assert!((reqs[0].tail - SENTENCE_PAUSE / 2.0).abs() < 1e-6);
        c.handle(Command::SetSpeed(9.0));
        assert_eq!(c.status().speed, 2.0, "speed is clamped");
    }

    #[test]
    fn pause_and_toggle() {
        let mut c = loaded(1);
        step(&mut c);
        c.handle(Command::Toggle);
        assert!(!c.status().playing && c.out_mut().paused);
        c.handle(Command::Toggle);
        assert!(c.status().playing && !c.out_mut().paused);
        c.handle(Command::Stop);
        let s = c.status();
        assert!(!s.playing && s.tag.is_none() && s.total == 0);
    }

    #[test]
    fn reports_status_only_when_it_changes() {
        let mut c = loaded(0);
        assert!(c.changed_status().is_some());
        assert!(c.changed_status().is_none());
        step(&mut c);
        assert!(c.changed_status().is_some(), "no longer buffering");
    }

    /// Plays clips instantly.
    struct InstantOut;

    impl AudioOut for InstantOut {
        fn append(&mut self, _: Vec<f32>, _: u32) {}
        fn queued(&self) -> usize {
            0
        }
        fn set_paused(&mut self, _: bool) {}
        fn clear(&mut self) {}
    }

    #[test]
    fn threaded_player_finishes_and_reports_voice_errors() {
        let (tx, rx) = mpsc::channel();
        let loader: Loader = Box::new(|model| match model {
            VoiceModel::Piper { .. } => anyhow::bail!("no such voice"),
            VoiceModel::Kokoro { .. } => Ok(Box::new(FakeSpeaker) as Box<dyn Speaker>),
        });
        let player = Player::spawn(
            || Ok(InstantOut),
            loader,
            1.0,
            move |e| {
                let _ = tx.send(e);
            },
        );
        player.send(Command::SetVoice(VoiceModel::Kokoro {
            dir: "x".into(),
            voice: "af_heart".into(),
        }));
        let s = script(&[("Intro", &["a", "b", "c"])]);
        player.send(Command::Load {
            tag: "t".into(),
            tracks: tracks(&s),
            start: 0,
            play: true,
        });
        let finished = wait_for(&rx, |e| matches!(e, Event::Status(s) if s.finished));
        assert!(finished, "played to the end");

        player.send(Command::SetVoice(VoiceModel::Piper { dir: "x".into() }));
        let failed = wait_for(
            &rx,
            |e| matches!(e, Event::Error(m) if m.contains("no such voice")),
        );
        assert!(failed, "voice errors are reported");
        drop(player);
    }

    fn wait_for(rx: &mpsc::Receiver<Event>, pred: impl Fn(&Event) -> bool) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(e) if pred(&e) => return true,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
        false
    }
}
