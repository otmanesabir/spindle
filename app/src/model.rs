//! What Spindle knows right now. The screen is always drawn from this alone.

use crate::jpeg::Image;
use crate::update::Offer;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub length: Duration,
    pub artwork: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Playback {
    #[default]
    Stopped,
    Playing,
    Paused,
    Loading,
}

#[derive(Clone, Copy, Debug)]
pub struct Position {
    pub at: Duration,
    pub when: Instant,
}

#[derive(Clone, Default)]
pub struct Player {
    pub playback: Playback,
    pub track: Option<Track>,
    pub position: Option<Position>,
    pub volume: u8,
    /// When the volume was last changed on this screen.
    pub volume_set: Option<Instant>,
    pub shuffle: bool,
    pub artwork: Option<Rc<Image>>,
    /// Another device that has taken over playback.
    /// The other device that has the music. Empty if none plays, but it is not here either.
    pub elsewhere: Option<String>,
}

impl Player {
    /// How much longer the volume is on screen in place of the song's progress.
    pub fn volume_shown(&self, now: Instant) -> Option<Duration> {
        const SHOWN: Duration = Duration::from_secs(4);
        let left = SHOWN.checked_sub(now.saturating_duration_since(self.volume_set?))?;
        (!left.is_zero() && self.elsewhere.is_none()).then_some(left)
    }

    pub fn elapsed(&self, now: Instant) -> Duration {
        let Some(position) = self.position else { return Duration::ZERO };
        let moved = match self.playback {
            Playback::Playing => now.saturating_duration_since(position.when),
            _ => Duration::ZERO,
        };
        let length = self.track.as_ref().map_or(Duration::ZERO, |track| track.length);
        (position.at + moved).min(length)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Shelf {
    #[default]
    Playlists,
    Albums,
    Recent,
}

impl Shelf {
    pub const ALL: [Shelf; 3] = [Shelf::Playlists, Shelf::Albums, Shelf::Recent];

    pub fn name(self) -> &'static str {
        match self {
            Shelf::Playlists => "Playlists",
            Shelf::Albums => "Albums",
            Shelf::Recent => "Recent",
        }
    }
}

/// A playlist or album.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Collection {
    pub uri: String,
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Load<T> {
    #[default]
    Waiting,
    Ready(T),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub button: Option<(String, Box<Action>)>,
}

/// A new version of Spindle, which is only looked for when the owner asks.
#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    Looking,
    Newest,
    Offered(Offer),
    Installing(Offer),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum View {
    Playing,
    Library { shelf: Shelf, page: usize },
    Tracks { collection: Collection, page: usize },
    Notice(Notice),
    Update(Update),
}

/// Where the owner was in the library, for as long as Spindle is open.
#[derive(Clone, Default)]
pub struct Places {
    shelf: Shelf,
    shelves: [usize; 3],
    /// The playlist or album that is open.
    collection: Option<Collection>,
    /// By address. Those on their first page are left out.
    collections: HashMap<String, usize>,
}

impl Places {
    pub fn remember(&mut self, view: &View) {
        match view {
            View::Library { shelf, page } => {
                (self.shelf, self.collection) = (*shelf, None);
                self.shelves[*shelf as usize] = *page;
            }
            View::Tracks { collection, page } => {
                self.collection = Some(collection.clone());
                match page {
                    0 => self.collections.remove(&collection.uri),
                    _ => self.collections.insert(collection.uri.clone(), *page),
                };
            }
            View::Playing | View::Notice(_) | View::Update(_) => {}
        }
    }

    pub fn shelf(&self, shelf: Shelf) -> View {
        View::Library { shelf, page: self.shelves[shelf as usize] }
    }

    pub fn last_shelf(&self) -> View {
        self.shelf(self.shelf)
    }

    pub fn tracks(&self, collection: &Collection) -> View {
        let page = self.collections.get(&collection.uri).copied().unwrap_or(0);
        View::Tracks { collection: collection.clone(), page }
    }

    pub fn last(&self) -> View {
        self.collection.as_ref().map_or_else(|| self.last_shelf(), |open| self.tracks(open))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    PlayPause,
    Next,
    Previous,
    Louder,
    Quieter,
    Volume(u8),
    Shuffle,
    PlayHere,
    Seek(u16),
    Show(View),
    Play { collection: Collection, track: Option<String> },
    Retry,
    SignIn,
    SaveReport,
    LookForUpdate,
    InstallUpdate(Offer),
    Quit,
}

#[derive(Clone)]
pub struct Model {
    pub view: View,
    pub places: Places,
    pub player: Player,
    pub shelf: Load<Vec<Collection>>,
    pub tracks: Load<Vec<Track>>,
    pub battery: Option<u8>,
    pub online: bool,
    /// Music from a phone plays without it, but there is no library.
    pub signed_out: bool,
    /// Whether the owner wants updates over Wi-Fi.
    pub updates: bool,
    /// A short message shown above the controls, such as "Headphones disconnected".
    pub message: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_moves_only_while_playing_and_stops_at_the_end() {
        let start = Instant::now();
        let later = start + Duration::from_secs(5);
        let mut player = Player {
            playback: Playback::Playing,
            track: Some(Track { length: Duration::from_secs(12), ..Track::default() }),
            position: Some(Position { at: Duration::from_secs(3), when: start }),
            ..Player::default()
        };
        assert_eq!(player.elapsed(later), Duration::from_secs(8));
        assert_eq!(player.elapsed(start + Duration::from_secs(60)), Duration::from_secs(12));
        player.playback = Playback::Paused;
        assert_eq!(player.elapsed(later), Duration::from_secs(3));
    }
}
