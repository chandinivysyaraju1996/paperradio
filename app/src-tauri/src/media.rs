//! Media keys and the Now Playing widget (macOS).
//!
//! The play/pause, next and previous keys — on the keyboard, in Control
//! Center, on AirPods and other headphones — control the player. Next and
//! previous jump by chapter, like the chapter buttons in the player bar.
//! Now Playing shows the paper's title, the section being read and the
//! listening mode.
//!
//! [`NowPlaying`] holds the logic and is the same everywhere; only
//! [`listen`] and [`show`] talk to the system, and both must run on the
//! main thread.

/// What a media key asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
}

/// What the Now Playing widget shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    /// The paper's title.
    pub title: String,
    /// The section being read; empty for the voice preview.
    pub section: String,
    /// The listening mode, e.g. "Whole paper".
    pub mode: String,
    pub playing: bool,
}

/// What the app asked the player to load.
#[derive(Clone, Debug, Default)]
pub struct Loaded {
    /// The player's tag for it ("<id>|<mode key>" or "preview").
    pub tag: String,
    pub title: String,
    pub mode: String,
    pub chapters: Vec<String>,
    /// Index of each chapter's first sentence (empty chapters share the
    /// next one's start).
    pub starts: Vec<usize>,
    pub total: usize,
}

/// The player as the media keys see it.
#[derive(Debug, Default)]
pub struct NowPlaying {
    loaded: Option<Loaded>,
    /// Index of the sentence playing, from the latest status of `loaded`.
    index: usize,
    /// What the widget shows now, to skip repeated updates.
    shown: Option<Info>,
}

/// One player status, as far as Now Playing cares.
#[derive(Clone, Copy, Debug)]
pub struct Status<'a> {
    pub tag: Option<&'a str>,
    pub index: usize,
    pub chapter: Option<usize>,
    pub playing: bool,
    pub finished: bool,
}

impl NowPlaying {
    /// Remembers what was just loaded; its statuses follow.
    pub fn load(&mut self, loaded: Loaded) {
        self.index = 0;
        self.loaded = Some(loaded);
    }

    /// Takes a player status and returns what the widget should show when
    /// that changed (`Some(None)` clears it).
    pub fn update(&mut self, status: Status) -> Option<Option<Info>> {
        let info = match status.tag {
            None => {
                self.loaded = None;
                None
            }
            Some(tag) => {
                // A status of what was loaded before: the new one's follow.
                let l = self.loaded.as_ref().filter(|l| l.tag == tag)?;
                self.index = status.index;
                let last = l.total.saturating_sub(1);
                let chapter = status
                    .chapter
                    .unwrap_or_else(|| chapter_of(&l.starts, status.index.min(last)));
                Some(Info {
                    title: l.title.clone(),
                    section: l.chapters.get(chapter).cloned().unwrap_or_default(),
                    mode: l.mode.clone(),
                    playing: status.playing && !status.finished,
                })
            }
        };
        if info == self.shown {
            return None;
        }
        self.shown = info.clone();
        Some(info)
    }

    /// Where next or previous goes from the sentence playing; `None` when
    /// nothing is loaded or there's no next chapter.
    pub fn target(&self, action: Action) -> Option<usize> {
        let l = self.loaded.as_ref()?;
        match action {
            Action::Next => next_chapter_target(&l.starts, self.index, l.total),
            Action::Previous => Some(previous_chapter_target(&l.starts, self.index)),
            _ => None,
        }
    }
}

/// Chapter containing sentence `index`.
fn chapter_of(starts: &[usize], index: usize) -> usize {
    starts.iter().rposition(|&s| s <= index).unwrap_or(0)
}

/// The start of this chapter, or of the one before when we're already at
/// (or just past) the start — like a music player. Same rule as the
/// player bar (`previousChapterTarget` in nav.ts).
fn previous_chapter_target(starts: &[usize], index: usize) -> usize {
    if starts.is_empty() {
        return 0;
    }
    let c = chapter_of(starts, index);
    if index.saturating_sub(starts[c]) > 1 {
        return starts[c];
    }
    starts[..c]
        .iter()
        .rev()
        .find(|&&s| s < starts[c])
        .copied()
        .unwrap_or(0)
}

/// Start of the next non-empty chapter, or `None` at the last one.
fn next_chapter_target(starts: &[usize], index: usize, total: usize) -> Option<usize> {
    starts.iter().copied().find(|&s| s > index && s < total)
}

#[cfg(target_os = "macos")]
pub use mac::{listen, show};

#[cfg(not(target_os = "macos"))]
pub fn listen(_on: impl Fn(Action) -> bool + 'static) {}

#[cfg(not(target_os = "macos"))]
pub fn show(_info: Option<&Info>) {}

#[cfg(target_os = "macos")]
mod mac {
    use super::{Action, Info};
    use block2::RcBlock;
    use objc2::runtime::AnyObject;
    use objc2_foundation::{NSMutableDictionary, NSNumber, NSString};
    use objc2_media_player::{
        MPMediaItemPropertyAlbumTitle, MPMediaItemPropertyArtist, MPMediaItemPropertyTitle,
        MPNowPlayingInfoCenter, MPNowPlayingInfoPropertyPlaybackRate, MPNowPlayingPlaybackState,
        MPRemoteCommand, MPRemoteCommandCenter, MPRemoteCommandHandlerStatus,
    };
    use std::rc::Rc;

    /// Sends the media keys to `on`, which returns false when there's
    /// nothing to act on. Call once, on the main thread.
    pub fn listen(on: impl Fn(Action) -> bool + 'static) {
        let on = Rc::new(on);
        let add = |command: objc2::rc::Retained<MPRemoteCommand>, action: Action| {
            let on = on.clone();
            let handler = RcBlock::new(move |_event| {
                if on(action) {
                    MPRemoteCommandHandlerStatus::Success
                } else {
                    MPRemoteCommandHandlerStatus::NoActionableNowPlayingItem
                }
            });
            // SAFETY: called on the main thread; the command center keeps
            // its own copy of the handler, and the returned token is only
            // needed to remove it, which we never do.
            unsafe {
                command.setEnabled(true);
                let _ = command.addTargetWithHandler(&handler);
            }
        };
        // SAFETY: the shared command center lives for the whole process.
        let center = unsafe { MPRemoteCommandCenter::sharedCommandCenter() };
        unsafe {
            add(center.playCommand(), Action::Play);
            add(center.pauseCommand(), Action::Pause);
            add(center.togglePlayPauseCommand(), Action::Toggle);
            add(center.nextTrackCommand(), Action::Next);
            add(center.previousTrackCommand(), Action::Previous);
        }
    }

    /// Shows `info` in Now Playing, or clears it. Main thread only.
    pub fn show(info: Option<&Info>) {
        // SAFETY: plain property calls on the shared info center with
        // values of the documented types.
        unsafe {
            let center = MPNowPlayingInfoCenter::defaultCenter();
            let Some(info) = info else {
                center.setNowPlayingInfo(None);
                center.setPlaybackState(MPNowPlayingPlaybackState::Stopped);
                return;
            };
            let dict = NSMutableDictionary::<NSString, AnyObject>::new();
            let title = NSString::from_str(&info.title);
            dict.insert(MPMediaItemPropertyTitle, &title);
            if !info.section.is_empty() {
                dict.insert(
                    MPMediaItemPropertyArtist,
                    &NSString::from_str(&info.section),
                );
            }
            dict.insert(
                MPMediaItemPropertyAlbumTitle,
                &NSString::from_str(&info.mode),
            );
            let rate = NSNumber::new_f64(if info.playing { 1.0 } else { 0.0 });
            dict.insert(MPNowPlayingInfoPropertyPlaybackRate, &rate);
            center.setNowPlayingInfo(Some(&dict));
            center.setPlaybackState(if info.playing {
                MPNowPlayingPlaybackState::Playing
            } else {
                MPNowPlayingPlaybackState::Paused
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paper() -> Loaded {
        Loaded {
            tag: "abc|full".into(),
            title: "Deep Residual Learning".into(),
            mode: "Whole paper".into(),
            chapters: vec![
                "Title".into(),
                "Abstract".into(),
                "Empty".into(),
                "Methods".into(),
            ],
            starts: vec![0, 1, 6, 6],
            total: 10,
        }
    }

    fn status(
        tag: Option<&str>,
        index: usize,
        chapter: Option<usize>,
        playing: bool,
    ) -> Status<'_> {
        Status {
            tag,
            index,
            chapter,
            playing,
            finished: false,
        }
    }

    #[test]
    fn shows_title_section_and_mode_once_per_change() {
        let mut np = NowPlaying::default();
        np.load(paper());
        let shown = np
            .update(status(Some("abc|full"), 2, Some(1), true))
            .unwrap()
            .unwrap();
        assert_eq!(shown.title, "Deep Residual Learning");
        assert_eq!(shown.section, "Abstract");
        assert_eq!(shown.mode, "Whole paper");
        assert!(shown.playing);
        // Next sentence of the same section: nothing to update.
        assert!(
            np.update(status(Some("abc|full"), 3, Some(1), true))
                .is_none()
        );
        // Paused: update.
        let paused = np
            .update(status(Some("abc|full"), 3, Some(1), false))
            .unwrap()
            .unwrap();
        assert!(!paused.playing);
        // New section.
        let methods = np
            .update(status(Some("abc|full"), 6, Some(3), false))
            .unwrap()
            .unwrap();
        assert_eq!(methods.section, "Methods");
    }

    #[test]
    fn finished_counts_as_paused_and_stop_clears() {
        let mut np = NowPlaying::default();
        np.load(paper());
        np.update(status(Some("abc|full"), 9, Some(3), true));
        let mut done = status(Some("abc|full"), 10, None, true);
        done.finished = true;
        let shown = np.update(done).unwrap().unwrap();
        assert!(!shown.playing);
        assert_eq!(shown.section, "Methods");
        assert_eq!(np.update(status(None, 0, None, false)), Some(None));
        assert_eq!(np.target(Action::Next), None);
        assert!(np.update(status(None, 0, None, false)).is_none());
    }

    #[test]
    fn ignores_statuses_of_something_else() {
        let mut np = NowPlaying::default();
        np.load(paper());
        assert_eq!(
            np.update(status(Some("other|skim"), 4, Some(1), true)),
            None
        );
    }

    #[test]
    fn next_and_previous_jump_by_chapter() {
        let mut np = NowPlaying::default();
        np.load(paper());
        np.update(status(Some("abc|full"), 4, Some(1), true));
        assert_eq!(np.target(Action::Next), Some(6));
        assert_eq!(np.target(Action::Previous), Some(1));
        np.update(status(Some("abc|full"), 6, Some(3), true));
        // At a chapter's start: back to the previous non-empty chapter.
        assert_eq!(np.target(Action::Previous), Some(1));
        // Last chapter: no next.
        assert_eq!(np.target(Action::Next), None);
        np.update(status(Some("abc|full"), 1, Some(1), true));
        assert_eq!(np.target(Action::Previous), Some(0));
    }

    #[test]
    fn chapter_targets_match_the_player_bar() {
        let starts = [0, 3, 3, 8];
        assert_eq!(chapter_of(&starts, 0), 0);
        assert_eq!(chapter_of(&starts, 3), 2);
        assert_eq!(chapter_of(&starts, 9), 3);
        assert_eq!(previous_chapter_target(&starts, 6), 3);
        assert_eq!(previous_chapter_target(&starts, 4), 0);
        assert_eq!(previous_chapter_target(&starts, 0), 0);
        assert_eq!(previous_chapter_target(&[], 5), 0);
        assert_eq!(next_chapter_target(&starts, 0, 10), Some(3));
        assert_eq!(next_chapter_target(&starts, 8, 10), None);
        assert_eq!(next_chapter_target(&starts, 0, 3), None);
    }
}
