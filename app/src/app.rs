//! Decides what Spindle does. It takes in events and returns effects, and touches nothing itself.

use crate::engine;
use crate::jpeg::Image;
use crate::kindle;
use crate::model::*;
use crate::oauth::Failure;
use std::rc::Rc;
use std::time::{Duration, Instant};

const LOW_BATTERY: u8 = 10;
const EMPTY_BATTERY: u8 = 5;
const VOLUME_STEP: u8 = 5;
/// How long after a pause the Kindle may fall asleep.
const PAUSE_LIMIT: Duration = Duration::from_secs(600);
const STAY_AWAKE_EVERY: Duration = Duration::from_secs(240);
const SHELF_AGE: Duration = Duration::from_secs(600);
/// How often the progress line moves.
const TICK: Duration = Duration::from_secs(10);

/// What still has to happen before music can play.
#[derive(Clone, Debug, PartialEq)]
pub enum Setup {
    /// `setup.txt` has not been filled in.
    Keys,
    Download,
    Failed(String),
    /// Spotify's player has expired and has to be replaced.
    Outdated,
    Starting,
    Pairing,
    SignIn,
    Done,
}

pub enum Event {
    Setup(Setup),
    Engine(engine::Event),
    Kindle(kindle::Event),
    NoSound,
    Battery { level: u8, charging: bool },
    Online(bool),
    Shelf(Shelf, Result<Vec<Collection>, Failure>),
    Tracks(String, Result<Vec<Track>, Failure>),
    Artwork(String, Option<Image>),
    Started(Result<(), Failure>),
    ActiveDevice(Option<String>),
    SignedIn(Result<(), Failure>),
    ReportSaved(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Resume,
    Pause,
    Next,
    Previous,
    Seek(Duration),
    Volume(u8),
    Shuffle(bool),
    Activate,
    Play {
        collection: String,
        track: Option<String>,
    },
    LoadShelf(Shelf),
    LoadTracks(Collection),
    LoadArtwork(String),
    FindActiveDevice,
    StayAwake,
    /// Puts Spindle in front of everything else.
    ComeForward,
    Hide,
    /// Lets Spotify apps on the same Wi-Fi find this device, or stops that.
    Pairing(bool),
    SetUp,
    Update,
    SignIn,
    SaveReport,
    Quit,
}

pub struct App {
    pub model: Model,
    setup: Setup,
    headphones: Option<bool>,
    active: bool,
    /// Set by "Play here" until this device has taken over.
    taking_over: bool,
    paused_at: Option<Instant>,
    awake_at: Option<Instant>,
    warned: bool,
    hidden: bool,
    shelves: [Option<(Instant, Vec<Collection>)>; 3],
}

fn notice(title: &str, body: &str, button: Option<(&str, Action)>) -> View {
    View::Notice(Notice {
        title: title.into(),
        body: body.into(),
        button: button.map(|(label, action)| (label.into(), Box::new(action))),
    })
}

fn explain(failure: &Failure) -> String {
    match failure {
        Failure::Expired => "Your Spotify sign-in has expired.".into(),
        Failure::Network(reason) => reason.clone(),
    }
}

fn setup_view(setup: &Setup) -> View {
    let library = View::Library { shelf: Shelf::Playlists, page: 0 };
    match setup {
        Setup::Keys => notice(
            "Finish setup on your computer",
            "Connect your Kindle with a USB cable, open the Spindle folder and fill in setup.txt. \
             The steps are written in the file. Then unplug the cable.",
            Some(("Continue", Action::Retry)),
        ),
        Setup::Download => notice(
            "Getting Spotify’s player",
            "This is a 13 MB download and takes about a minute.",
            None,
        ),
        Setup::Failed(reason) => {
            notice("Setup didn’t finish", reason, Some(("Try again", Action::Retry)))
        }
        Setup::Outdated => notice(
            "Spotify’s player needs an update",
            "Spotify stops old versions from playing after about three months. The update is a \
             13 MB download.",
            Some(("Update", Action::Retry)),
        ),
        Setup::Starting => notice("Starting", "This takes a few seconds.", None),
        Setup::Pairing => notice(
            "Choose Spindle in Spotify",
            "On your phone, use the same Wi-Fi as this Kindle. Open Spotify, play any song, tap \
             the devices icon and choose Spindle. You only do this once.",
            None,
        ),
        Setup::SignIn => notice(
            "Sign in to see your library",
            "Spotify’s sign-in page opens in the Kindle browser. When it says Spindle is \
             connected, you come back here.",
            Some(("Sign in", Action::SignIn)),
        ),
        Setup::Done => library,
    }
}

impl App {
    pub fn new() -> Self {
        let model = Model {
            view: setup_view(&Setup::Starting),
            player: Player::default(),
            shelf: Load::Waiting,
            tracks: Load::Waiting,
            battery: None,
            online: true,
            message: None,
        };
        Self {
            model,
            setup: Setup::Starting,
            headphones: None,
            active: false,
            taking_over: false,
            paused_at: None,
            awake_at: None,
            warned: false,
            hidden: false,
            shelves: [None, None, None],
        }
    }

    fn sounding(&self) -> bool {
        self.active
            && matches!(self.model.player.playback, Playback::Playing | Playback::Loading)
            && self.model.player.track.is_some()
    }

    fn say(&mut self, message: &str) {
        self.model.message = Some(message.to_owned());
    }

    fn enter(&mut self, setup: Setup, now: Instant) -> Vec<Effect> {
        if self.setup == setup {
            return Vec::new();
        }
        let before = std::mem::replace(&mut self.setup, setup);
        let mut effects = self.show(setup_view(&self.setup), now);
        if before == Setup::Pairing {
            effects.push(Effect::Pairing(false));
        } else if self.setup == Setup::Pairing {
            effects.push(Effect::Pairing(true));
        }
        effects
    }

    fn show(&mut self, view: View, now: Instant) -> Vec<Effect> {
        let mut effects = Vec::new();
        match &view {
            View::Library { shelf, .. } => {
                let kept = &self.shelves[*shelf as usize];
                match kept.as_ref().filter(|(at, _)| now.duration_since(*at) < SHELF_AGE) {
                    Some((_, kept)) => self.model.shelf = Load::Ready(kept.clone()),
                    None => {
                        self.model.shelf = Load::Waiting;
                        effects.push(Effect::LoadShelf(*shelf));
                    }
                }
            }
            View::Tracks { collection, .. } => {
                let same = matches!(&self.model.view, View::Tracks { collection: shown, .. }
                    if shown.uri == collection.uri);
                if !same {
                    self.model.tracks = Load::Waiting;
                    effects.push(Effect::LoadTracks(collection.clone()));
                }
            }
            View::Playing | View::Notice(_) => {}
        }
        self.model.view = view;
        effects
    }

    pub fn act(&mut self, action: Action, now: Instant) -> Vec<Effect> {
        let sounding = self.sounding();
        let player = &mut self.model.player;
        match action {
            Action::PlayPause if sounding => self.pause(now),
            Action::PlayPause => match self.headphones {
                Some(false) => {
                    self.say("Connect your headphones first");
                    Vec::new()
                }
                _ => {
                    self.model.message = None;
                    self.model.player.playback = Playback::Loading;
                    vec![Effect::Resume]
                }
            },
            Action::Next => vec![Effect::Next],
            Action::Previous => vec![Effect::Previous],
            Action::Louder | Action::Quieter => {
                player.volume = match action {
                    Action::Louder => (player.volume + VOLUME_STEP).min(100),
                    _ => player.volume.saturating_sub(VOLUME_STEP),
                };
                vec![Effect::Volume(player.volume)]
            }
            Action::Shuffle => {
                player.shuffle = !player.shuffle;
                vec![Effect::Shuffle(player.shuffle)]
            }
            Action::PlayHere => {
                self.taking_over = true;
                player.playback = Playback::Loading;
                vec![Effect::Activate]
            }
            Action::Seek(part) => {
                let Some(track) = &player.track else { return Vec::new() };
                let to = track.length * u32::from(part) / 1000;
                player.position = Some(Position { at: to, when: now });
                vec![Effect::Seek(to)]
            }
            Action::Show(view) => self.show(view, now),
            Action::Play { collection, track } => {
                self.model.view = View::Playing;
                if self.headphones == Some(false) {
                    self.say("Connect your headphones first");
                    return Vec::new();
                }
                self.model.message = None;
                self.model.player.playback = Playback::Loading;
                vec![Effect::Play { collection: collection.uri, track }]
            }
            Action::Retry => match self.model.view.clone() {
                View::Library { shelf, .. } => {
                    self.model.shelf = Load::Waiting;
                    vec![Effect::LoadShelf(shelf)]
                }
                View::Tracks { collection, .. } => {
                    self.model.tracks = Load::Waiting;
                    vec![Effect::LoadTracks(collection)]
                }
                _ => {
                    let outdated = self.setup == Setup::Outdated;
                    let mut effects = self.enter(Setup::Starting, now);
                    self.model.view = setup_view(&self.setup);
                    effects.push(if outdated { Effect::Update } else { Effect::SetUp });
                    effects
                }
            },
            Action::SignIn => vec![Effect::SignIn],
            Action::SaveReport => vec![Effect::SaveReport],
            // Music goes on while the owner reads. Closing Spindle when it is quiet ends it.
            Action::Quit if sounding => {
                self.hidden = true;
                self.model.view = View::Playing;
                vec![Effect::Hide]
            }
            Action::Quit => vec![Effect::Quit],
        }
    }

    fn pause(&mut self, now: Instant) -> Vec<Effect> {
        let player = &mut self.model.player;
        player.position = Some(Position { at: player.elapsed(now), when: now });
        player.playback = Playback::Paused;
        self.paused_at = Some(now);
        vec![Effect::Pause]
    }

    pub fn handle(&mut self, event: Event, now: Instant) -> Vec<Effect> {
        match event {
            Event::Setup(setup) => self.enter(setup, now),
            Event::Engine(event) => self.engine(event, now),
            Event::Kindle(kindle::Event::Headphones(connected)) => {
                self.headphones = Some(connected);
                if connected {
                    self.model.message = None;
                    return Vec::new();
                }
                self.say("Headphones disconnected");
                if self.sounding() { self.pause(now) } else { Vec::new() }
            }
            Event::Kindle(kindle::Event::Sleeping) => self.stay_awake(now),
            Event::NoSound => {
                self.say("No sound. Check that your headphones are connected.");
                self.pause(now)
            }
            Event::Battery { level, charging } => self.battery(level, charging, now),
            Event::Online(online) => {
                let was = std::mem::replace(&mut self.model.online, online);
                let back = online && !was;
                match (&self.model.view, &self.model.shelf, &self.model.tracks) {
                    (View::Library { .. }, Load::Failed(_), _)
                    | (View::Tracks { .. }, _, Load::Failed(_))
                        if back =>
                    {
                        self.act(Action::Retry, now)
                    }
                    _ => Vec::new(),
                }
            }
            Event::Shelf(shelf, result) => {
                let load = match result {
                    Ok(found) => {
                        self.shelves[shelf as usize] = Some((now, found.clone()));
                        Load::Ready(found)
                    }
                    Err(Failure::Expired) => return self.enter(Setup::SignIn, now),
                    Err(failure) => Load::Failed(explain(&failure)),
                };
                if matches!(self.model.view, View::Library { shelf: shown, .. } if shown == shelf) {
                    self.model.shelf = load;
                }
                Vec::new()
            }
            Event::Tracks(uri, result) => {
                let load = match result {
                    Ok(found) => Load::Ready(found),
                    Err(Failure::Expired) => return self.enter(Setup::SignIn, now),
                    Err(failure) => Load::Failed(explain(&failure)),
                };
                if matches!(&self.model.view, View::Tracks { collection, .. } if collection.uri == uri)
                {
                    self.model.tracks = load;
                }
                Vec::new()
            }
            Event::Artwork(url, image) => {
                let wanted = self.model.player.track.as_ref().and_then(|t| t.artwork.as_ref());
                if wanted == Some(&url) {
                    self.model.player.artwork = image.map(Rc::new);
                }
                Vec::new()
            }
            Event::Started(Ok(())) => Vec::new(),
            Event::Started(Err(Failure::Expired)) => self.enter(Setup::SignIn, now),
            Event::Started(Err(failure)) => {
                self.model.player.playback = Playback::Paused;
                self.say(&explain(&failure));
                Vec::new()
            }
            Event::ActiveDevice(name) => {
                if self.model.player.elsewhere.is_some() {
                    self.model.player.elsewhere = Some(name.unwrap_or("another device".into()));
                }
                Vec::new()
            }
            Event::SignedIn(Ok(())) => {
                self.shelves = [None, None, None];
                let mut effects = self.enter(Setup::Done, now);
                effects.push(Effect::ComeForward);
                effects
            }
            Event::SignedIn(Err(failure)) => {
                if self.setup == Setup::SignIn {
                    self.model.view = notice(
                        "Sign-in didn’t finish",
                        &explain(&failure),
                        Some(("Try again", Action::SignIn)),
                    );
                }
                vec![Effect::ComeForward]
            }
            Event::ReportSaved(saved) => {
                self.model.view = match saved {
                    true => notice(
                        "Report saved",
                        "It is in the Spindle folder on your Kindle, as report.txt. It holds no \
                         names, songs or sign-in details.",
                        Some(("Try again", Action::Retry)),
                    ),
                    false => notice(
                        "The report couldn’t be saved",
                        "Your Kindle may be full, or still connected to a computer.",
                        Some(("Try again", Action::SaveReport)),
                    ),
                };
                Vec::new()
            }
        }
    }

    fn engine(&mut self, event: engine::Event, now: Instant) -> Vec<Effect> {
        match event {
            engine::Event::Account { paired: false, .. } => self.enter(Setup::Pairing, now),
            engine::Event::Account { paired: true, active } => {
                let mut effects = self.active(active, now);
                if matches!(self.setup, Setup::Starting | Setup::Pairing) {
                    effects.extend(self.enter(Setup::Done, now));
                }
                effects
            }
            engine::Event::Active(active) => self.active(active, now),
            engine::Event::Playback(playback) => self.playback(playback, now),
            engine::Event::Position(at, _) => {
                self.model.player.position = Some(Position { at, when: now });
                Vec::new()
            }
            engine::Event::Track(track) => self.track(track, now),
            engine::Event::Volume(volume) => {
                self.model.player.volume = volume;
                Vec::new()
            }
            engine::Event::Shuffle(on) => {
                self.model.player.shuffle = on;
                Vec::new()
            }
            engine::Event::Refused(_) => {
                if self.model.player.playback == Playback::Loading {
                    self.model.player.playback = Playback::Paused;
                    self.say("Spotify couldn’t do that. Try again.");
                }
                Vec::new()
            }
            engine::Event::Expired => {
                self.model.player.playback = Playback::Stopped;
                self.enter(Setup::Outdated, now)
            }
            engine::Event::Broken => {
                self.model.player.playback = Playback::Stopped;
                self.setup = Setup::Starting;
                self.model.view = notice(
                    "Spotify’s player keeps stopping",
                    "Try again, or save a report to see what happened.",
                    Some(("Save a report", Action::SaveReport)),
                );
                Vec::new()
            }
        }
    }

    fn active(&mut self, active: bool, _now: Instant) -> Vec<Effect> {
        let was = std::mem::replace(&mut self.active, active);
        let player = &mut self.model.player;
        if active {
            player.elsewhere = None;
            if std::mem::take(&mut self.taking_over) {
                return vec![Effect::Resume];
            }
        } else if was && player.track.is_some() {
            player.playback = Playback::Paused;
            player.elsewhere = Some("another device".into());
            return vec![Effect::FindActiveDevice];
        }
        Vec::new()
    }

    fn playback(&mut self, playback: Playback, now: Instant) -> Vec<Effect> {
        let player = &mut self.model.player;
        if player.playback == Playback::Playing && playback != Playback::Playing {
            player.position = Some(Position { at: player.elapsed(now), when: now });
        } else if player.playback != Playback::Playing
            && playback == Playback::Playing
            && let Some(position) = &mut player.position
        {
            position.when = now;
        }
        player.playback = playback;
        match playback {
            Playback::Playing | Playback::Loading => {
                self.paused_at = None;
                if self.headphones == Some(false) {
                    self.say("Connect your headphones first");
                    return self.pause(now);
                }
                self.stay_awake(now)
            }
            Playback::Paused | Playback::Stopped => {
                self.paused_at.get_or_insert(now);
                Vec::new()
            }
        }
    }

    fn track(&mut self, track: Option<Track>, now: Instant) -> Vec<Effect> {
        let player = &mut self.model.player;
        let changed = player.track.as_ref().map(|t| &t.uri) != track.as_ref().map(|t| &t.uri);
        let artwork = track.as_ref().and_then(|track| track.artwork.clone());
        let shown = player.track.as_ref().and_then(|track| track.artwork.clone());
        player.track = track;
        if changed {
            player.position = Some(Position { at: Duration::ZERO, when: now });
        }
        if artwork == shown {
            return Vec::new();
        }
        player.artwork = None;
        artwork.map(Effect::LoadArtwork).into_iter().collect()
    }

    fn battery(&mut self, level: u8, charging: bool, now: Instant) -> Vec<Effect> {
        self.model.battery = Some(level);
        if charging || level > LOW_BATTERY {
            self.warned = false;
        } else if level <= EMPTY_BATTERY && self.sounding() {
            self.say("Battery empty. Charge your Kindle to keep listening.");
            return self.pause(now);
        } else if !std::mem::replace(&mut self.warned, true) {
            self.say("Battery low");
        }
        Vec::new()
    }

    fn may_sleep(&self, now: Instant) -> bool {
        match self.paused_at {
            Some(at) => now.duration_since(at) >= PAUSE_LIMIT,
            None => !self.sounding(),
        }
    }

    fn stay_awake(&mut self, now: Instant) -> Vec<Effect> {
        if self.may_sleep(now) {
            return Vec::new();
        }
        self.awake_at = Some(now);
        vec![Effect::StayAwake]
    }

    pub fn show_again(&mut self) -> Vec<Effect> {
        self.hidden = false;
        vec![Effect::ComeForward]
    }

    /// Called whenever `next_tick` has passed.
    pub fn tick(&mut self, now: Instant) -> Vec<Effect> {
        if self.hidden && self.may_sleep(now) {
            return vec![Effect::Quit];
        }
        match self.awake_at {
            Some(at) if now.duration_since(at) < STAY_AWAKE_EVERY => Vec::new(),
            _ => self.stay_awake(now),
        }
    }

    /// When the screen or the Kindle next needs attention without anything having happened.
    pub fn next_tick(&self, now: Instant) -> Option<Duration> {
        if self.model.player.playback == Playback::Playing {
            let into = self.model.player.elapsed(now).as_millis() % TICK.as_millis();
            return Some(TICK - Duration::from_millis(into as u64) + Duration::from_millis(5));
        }
        let left = self.paused_at.map(|at| PAUSE_LIMIT.saturating_sub(now.duration_since(at)));
        match self.may_sleep(now) {
            true => self.hidden.then_some(Duration::ZERO),
            false => Some(left.unwrap_or(STAY_AWAKE_EVERY).min(STAY_AWAKE_EVERY)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::Event as E;

    fn song(name: &str) -> Track {
        Track {
            uri: format!("spotify:track:{name}"),
            title: name.into(),
            length: Duration::from_secs(200),
            artwork: Some(format!("https://example.com/{name}")),
            ..Track::default()
        }
    }

    fn playing(now: Instant) -> App {
        let mut app = App::new();
        app.handle(Event::Engine(E::Account { paired: true, active: true }), now);
        app.handle(Event::Kindle(kindle::Event::Headphones(true)), now);
        app.handle(Event::Engine(E::Track(Some(song("a")))), now);
        app.handle(Event::Engine(E::Playback(Playback::Playing)), now);
        app
    }

    fn seconds(count: u64) -> Duration {
        Duration::from_secs(count)
    }

    #[test]
    fn losing_headphones_pauses_and_never_restarts_by_itself() {
        let now = Instant::now();
        let mut app = playing(now);
        let headphones = |connected| Event::Kindle(kindle::Event::Headphones(connected));
        assert_eq!(app.handle(headphones(false), now), [Effect::Pause]);
        assert_eq!(app.model.message.as_deref(), Some("Headphones disconnected"));
        assert_eq!(app.act(Action::PlayPause, now), []);
        // Starting from a phone must not play into nothing either.
        assert_eq!(app.handle(Event::Engine(E::Playback(Playback::Playing)), now), [Effect::Pause]);
        assert_eq!(app.handle(headphones(true), now), []);
        assert_eq!(app.act(Action::PlayPause, now), [Effect::Resume]);
    }

    #[test]
    fn stays_awake_while_playing_and_for_ten_minutes_after() {
        let now = Instant::now();
        let mut app = playing(now);
        let sleeping = || Event::Kindle(kindle::Event::Sleeping);
        assert_eq!(app.handle(sleeping(), now + seconds(9000)), [Effect::StayAwake]);
        assert_eq!(app.tick(now + seconds(9001)), []);
        assert_eq!(app.tick(now + seconds(9240)), [Effect::StayAwake]);
        let paused = now + seconds(9300);
        app.act(Action::PlayPause, paused);
        app.handle(Event::Engine(E::Playback(Playback::Paused)), paused + seconds(1));
        assert_eq!(app.handle(sleeping(), paused + seconds(599)), [Effect::StayAwake]);
        assert_eq!(app.handle(sleeping(), paused + seconds(600)), []);
        assert_eq!(app.next_tick(paused + seconds(600)), None);
    }

    #[test]
    fn closing_keeps_the_music_and_ends_ten_minutes_after_it_stops() {
        let now = Instant::now();
        let mut app = playing(now);
        assert_eq!(app.act(Action::Quit, now), [Effect::Hide]);
        assert_eq!(app.show_again(), [Effect::ComeForward]);
        app.act(Action::Quit, now);
        let headphones = Event::Kindle(kindle::Event::Headphones(false));
        assert_eq!(app.handle(headphones, now), [Effect::Pause]);
        assert_eq!(app.next_tick(now + seconds(500)), Some(seconds(100)));
        assert_ne!(app.tick(now + seconds(599)), [Effect::Quit]);
        assert_eq!(app.tick(now + seconds(600)), [Effect::Quit]);
        let mut quiet = App::new();
        assert_eq!(quiet.act(Action::Quit, now), [Effect::Quit]);
    }

    #[test]
    fn warns_once_on_low_battery_and_stops_when_empty() {
        let now = Instant::now();
        let mut app = playing(now);
        let battery = |level, charging| Event::Battery { level, charging };
        assert_eq!(app.handle(battery(11, false), now), []);
        assert_eq!(app.model.message, None);
        app.handle(battery(10, false), now);
        assert_eq!(app.model.message.take().as_deref(), Some("Battery low"));
        app.handle(battery(9, false), now);
        assert_eq!(app.model.message, None);
        assert_eq!(app.handle(battery(4, true), now), []);
        assert_eq!(app.handle(battery(5, false), now), [Effect::Pause]);
    }

    #[test]
    fn another_device_taking_over_is_named_and_can_be_taken_back() {
        let now = Instant::now();
        let mut app = playing(now);
        assert_eq!(app.handle(Event::Engine(E::Active(false)), now), [Effect::FindActiveDevice]);
        app.handle(Event::ActiveDevice(Some("Kitchen".into())), now);
        assert_eq!(app.model.player.elsewhere.as_deref(), Some("Kitchen"));
        assert_eq!(app.act(Action::PlayHere, now), [Effect::Activate]);
        assert_eq!(app.handle(Event::Engine(E::Active(true)), now), [Effect::Resume]);
        assert_eq!(app.model.player.elsewhere, None);
        assert_eq!(app.handle(Event::Engine(E::Active(true)), now), []);
    }

    #[test]
    fn an_expired_sign_in_asks_again_and_keeps_the_music() {
        let now = Instant::now();
        let mut app = playing(now);
        let effects = app.handle(Event::Shelf(Shelf::Playlists, Err(Failure::Expired)), now);
        assert_eq!(effects, []);
        assert!(matches!(&app.model.view, View::Notice(n) if n.title.starts_with("Sign in")));
        assert!(app.sounding());
        assert_eq!(
            app.handle(Event::SignedIn(Ok(())), now),
            [Effect::LoadShelf(Shelf::Playlists), Effect::ComeForward]
        );
    }

    #[test]
    fn late_replies_never_replace_what_is_on_screen() {
        let now = Instant::now();
        let mut app = playing(now);
        app.act(Action::Show(View::Library { shelf: Shelf::Albums, page: 0 }), now);
        app.handle(Event::Shelf(Shelf::Playlists, Ok(vec![Collection::default()])), now);
        assert_eq!(app.model.shelf, Load::Waiting);
        let image = || Some(Image { width: 1, height: 1, pixels: vec![0] });
        app.handle(Event::Engine(E::Track(Some(song("b")))), now);
        app.handle(Event::Artwork("https://example.com/a".into(), image()), now);
        assert!(app.model.player.artwork.is_none());
        app.handle(Event::Artwork("https://example.com/b".into(), image()), now);
        assert!(app.model.player.artwork.is_some());
        // The kept list is shown at once and refreshed after ten minutes.
        let show = || Action::Show(View::Library { shelf: Shelf::Playlists, page: 0 });
        assert_eq!(app.act(show(), now + seconds(1)), []);
        assert_eq!(app.act(show(), now + seconds(700)), [Effect::LoadShelf(Shelf::Playlists)]);
    }

    #[test]
    fn losing_wifi_keeps_the_music_and_reloads_the_library_afterwards() {
        let now = Instant::now();
        let mut app = playing(now);
        assert_eq!(app.handle(Event::Online(false), now), []);
        assert!(app.sounding() && !app.model.online);
        let buffering = Event::Engine(E::Playback(Playback::Loading));
        assert_eq!(app.handle(buffering, now), [Effect::StayAwake]);
        assert_eq!(app.handle(Event::Online(true), now), []);
        app.handle(Event::Online(false), now);
        let failed = Err(Failure::Network("Spindle can’t reach Spotify.".into()));
        app.act(Action::Show(View::Library { shelf: Shelf::Playlists, page: 0 }), now);
        app.handle(Event::Shelf(Shelf::Playlists, failed), now);
        assert_eq!(app.handle(Event::Online(true), now), [Effect::LoadShelf(Shelf::Playlists)]);
        assert_eq!(app.handle(Event::Online(true), now), []);
    }

    #[test]
    fn an_old_or_broken_player_is_explained() {
        let now = Instant::now();
        let mut app = playing(now);
        assert_eq!(app.handle(Event::Engine(E::Expired), now), []);
        assert_eq!(app.act(Action::Retry, now), [Effect::Update]);
        assert_eq!(app.handle(Event::Engine(E::Broken), now), []);
        let View::Notice(notice) = &app.model.view else { panic!() };
        assert_eq!(*notice.button.as_ref().unwrap().1, Action::SaveReport);
    }

    #[test]
    fn pairing_opens_the_network_only_while_it_lasts() {
        let now = Instant::now();
        let mut app = App::new();
        let account = |paired| Event::Engine(E::Account { paired, active: false });
        assert_eq!(app.handle(account(false), now), [Effect::Pairing(true)]);
        assert_eq!(app.handle(account(false), now), []);
        let done = [Effect::LoadShelf(Shelf::Playlists), Effect::Pairing(false)];
        assert_eq!(app.handle(account(true), now), done);
    }

    #[test]
    fn progress_is_redrawn_at_most_every_ten_seconds() {
        let now = Instant::now();
        let mut app = playing(now);
        app.handle(Event::Engine(E::Position(seconds(13), Playback::Playing)), now);
        let wait = app.next_tick(now).unwrap();
        assert!(wait > seconds(7) && wait < Duration::from_millis(7100), "{wait:?}");
    }
}
