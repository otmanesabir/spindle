//! Decides what Spindle does. It takes in events and returns effects, and touches nothing itself.

use crate::buttons::Button;
use crate::engine;
use crate::jpeg::Image;
use crate::kindle::{self, Output};
use crate::model::*;
use crate::oauth::Failure;
use crate::port::Trouble;
use crate::update::Offer;
use std::rc::Rc;
use std::time::{Duration, Instant};

const LOW_BATTERY: u8 = 10;
const EMPTY_BATTERY: u8 = 5;
const VOLUME_STEP: u8 = 5;
/// Spotify's player repeats each change. A late answer must not undo the taps after it.
const VOLUME_ANSWER: Duration = Duration::from_secs(1);
/// How long after the last sound the Kindle may fall asleep.
const QUIET_LIMIT: Duration = Duration::from_secs(600);
/// How often to look after the Kindle while nobody is looking at the screen.
const QUIET_TICK: Duration = Duration::from_secs(180);
/// How long "Play here" may take before a change of device no longer means the owner's tap.
const TAKEOVER_LIMIT: Duration = Duration::from_secs(30);
const SHELF_AGE: Duration = Duration::from_secs(600);
/// How often the progress line moves.
const TICK: Duration = Duration::from_secs(10);
/// A song that has reached its end sits just before a step, so the next one can be very near.
const SHORTEST_TICK: Duration = Duration::from_secs(1);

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
    /// Spotify cannot be reached, so its player has not been started.
    Unreachable,
    Pairing,
    SignIn,
    /// Spotify's player ended several times in a row.
    Broken,
    /// A computer is using the drive.
    Computer,
    Done,
}

pub enum Event {
    Setup(Setup),
    Engine(engine::Event),
    Kindle(kindle::Event),
    NoSound,
    /// The headphones in the USB-C port cannot be used.
    Headphones(Trouble),
    Button(Button),
    /// The newest version, if there is a newer one.
    Update(Result<Option<Offer>, String>),
    /// Whether the new version is ready to be installed.
    Updated(Result<(), String>),
    Battery {
        level: u8,
        charging: bool,
    },
    Online(bool),
    Shelf(Shelf, Result<Vec<Collection>, Failure>),
    Tracks(String, Result<Vec<Track>, Failure>),
    Artwork(String, Option<Image>),
    Started(Result<(), Failure>),
    /// What Spotify says is playing, which may be nothing, as after a crash of the player.
    ActiveDevice(Option<String>),
    /// Setup that needed Spotify can go on.
    Reachable {
        update: bool,
    },
    /// The code from the computer has been traded, or refused, after waiting for Spotify.
    SignedIn,
    /// Whether the sign-in file is on the drive.
    SignInReady(bool),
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
    /// Lets go of USB-C headphones before the Kindle sleeps.
    Rest,
    /// Switches Bluetooth on, so that headphones can connect.
    Listen,
    /// Ends Spotify's player, so that nothing uses the drive while a computer does.
    Release,
    /// Puts Spindle in front of everything else.
    ComeForward,
    Hide,
    /// Lets Spotify apps on the same Wi-Fi find this device, or stops that.
    Pairing(bool),
    SetUp,
    Update,
    /// Puts the file on the drive with which the owner signs in on a computer.
    SignIn,
    SaveReport,
    LookForUpdate,
    InstallUpdate(Offer),
    /// Ends Spindle, so that the new version is installed and opened.
    Reopen,
    Quit,
}

#[derive(Clone)]
pub struct App {
    pub model: Model,
    setup: Setup,
    /// Where sound goes, once the Kindle has said so.
    output: Option<Output>,
    active: bool,
    /// When "Play here" was tapped, until this device has taken over.
    taking_over: Option<Instant>,
    /// Another device plays. If the music then moves here, it is already playing.
    playing_there: bool,
    /// When music was last heard or asked for, unless it plays. Waiting for a lost connection
    /// counts as quiet, or it would keep the Kindle awake until the battery is empty.
    quiet_since: Option<Instant>,
    pub quiet_limit: Duration,
    /// Since when the player says that it plays, and when it last sent any sound.
    pub playing_since: Option<Instant>,
    pub heard: Option<Instant>,
    /// Since when phones on the same Wi-Fi can reach the player.
    pairing_since: Option<Instant>,
    /// How often to look after the Kindle.
    pub quiet_tick: Duration,
    /// When the Kindle was last looked after.
    tended_at: Option<Instant>,
    warned: bool,
    hidden: bool,
    /// Whether the owner can see the window at all.
    pub visible: bool,
    shelves: [Option<(Instant, Vec<Collection>)>; 3],
    /// Which songs `model.tracks` holds and since when.
    songs_of: Option<(Instant, String)>,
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
        Failure::Refused => "The sign-in came too late or was used before. Connect your Kindle \
             again and run Spindle’s installer once more. Tap Spindle right after."
            .into(),
        Failure::Network(reason) => reason.clone(),
    }
}

fn setup_view(setup: &Setup, places: &Places) -> View {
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
        Setup::Unreachable => notice(
            "Waiting for Spotify",
            "Check that your Kindle is connected to Wi-Fi. Spindle goes on by itself.",
            None,
        ),
        Setup::Pairing => notice(
            "Choose Spindle in Spotify",
            "On your phone, use the same Wi-Fi as this Kindle. Open Spotify, play any song, tap \
             the devices icon and choose Spindle. You only do this once.",
            None,
        ),
        Setup::Computer => notice(
            "Connected to a computer",
            "Music needs the drive your computer is using. Spindle goes on when you eject the \
             Kindle.",
            None,
        ),
        Setup::Broken => notice(
            "Spotify’s player keeps stopping",
            "Try again, or save a report to see what happened.",
            Some(("Save a report", Action::SaveReport)),
        ),
        Setup::SignIn => notice(
            "Sign in to see your library",
            "Connect your Kindle to your computer with a USB cable and run Spindle’s installer \
             there again. It opens Spotify’s page and ejects the Kindle.\nWithout signing in, \
             you can choose Spindle in Spotify on your phone and play music from there.",
            None,
        ),
        Setup::Done => places.last(),
    }
}

impl App {
    pub fn new() -> Self {
        let model = Model {
            view: setup_view(&Setup::Starting, &Places::default()),
            places: Places::default(),
            player: Player::default(),
            shelf: Load::Waiting,
            tracks: Load::Waiting,
            battery: None,
            online: true,
            signed_out: false,
            updates: false,
            message: None,
        };
        Self {
            model,
            setup: Setup::Starting,
            output: None,
            active: false,
            taking_over: None,
            playing_there: false,
            quiet_since: None,
            quiet_limit: QUIET_LIMIT,
            quiet_tick: QUIET_TICK,
            playing_since: None,
            heard: None,
            pairing_since: None,
            tended_at: None,
            warned: false,
            hidden: false,
            visible: true,
            shelves: [None, None, None],
            songs_of: None,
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

    /// While a computer uses the drive, nothing that was still under way changes the screen.
    fn enter(&mut self, setup: Setup, now: Instant) -> Vec<Effect> {
        match self.setup == Setup::Computer {
            true => Vec::new(),
            false => self.go_on(setup, now),
        }
    }

    fn go_on(&mut self, setup: Setup, now: Instant) -> Vec<Effect> {
        if self.setup == setup {
            return Vec::new();
        }
        let before = std::mem::replace(&mut self.setup, setup);
        self.model.signed_out = self.setup == Setup::SignIn;
        self.pairing_since = (self.setup == Setup::Pairing).then_some(now);
        let mut effects = self.show(setup_view(&self.setup, &self.model.places), now);
        if before == Setup::Pairing {
            effects.push(Effect::Pairing(false));
        } else if self.setup == Setup::Pairing {
            effects.push(Effect::Pairing(true));
        }
        if self.setup == Setup::SignIn {
            effects.push(Effect::SignIn);
        }
        effects
    }

    fn sign_in(&mut self, failure: &Failure, now: Instant) -> Vec<Effect> {
        let effects = self.enter(Setup::SignIn, now);
        if *failure == Failure::Refused && !effects.is_empty() {
            self.model.view = notice("Sign-in didn’t finish", &explain(failure), None);
        }
        effects
    }

    fn show(&mut self, view: View, now: Instant) -> Vec<Effect> {
        let mut effects = Vec::new();
        match &view {
            View::Library { .. } | View::Tracks { .. } if self.setup == Setup::SignIn => {
                self.model.view = setup_view(&self.setup, &self.model.places);
                return vec![Effect::SignIn];
            }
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
                let kept = self.songs_of.as_ref().is_some_and(|(at, uri)| {
                    *uri == collection.uri && now.duration_since(*at) < SHELF_AGE
                });
                if !same && !kept {
                    self.songs_of = None;
                    self.model.tracks = Load::Waiting;
                    effects.push(Effect::LoadTracks(collection.clone()));
                }
            }
            View::Playing | View::Notice(_) | View::Update(_) => {}
        }
        self.model.places.remember(&view);
        self.model.view = view;
        effects
    }

    pub fn act(&mut self, action: Action, now: Instant) -> Vec<Effect> {
        let sounding = self.sounding();
        let player = &mut self.model.player;
        match action {
            Action::PlayPause if sounding => self.pause(now),
            Action::PlayPause if self.output == Some(Output::Nothing) => self.ask_for_headphones(),
            Action::PlayPause => {
                self.model.message = None;
                player.playback = Playback::Loading;
                self.quiet_since = Some(now);
                vec![Effect::Resume]
            }
            Action::Next => vec![Effect::Next],
            Action::Previous => vec![Effect::Previous],
            Action::Louder | Action::Quieter | Action::Volume(_) => {
                player.volume = match action {
                    Action::Volume(percent) => percent,
                    Action::Louder => (player.volume + VOLUME_STEP).min(100),
                    _ => player.volume.saturating_sub(VOLUME_STEP),
                };
                player.volume_set = Some(now);
                vec![Effect::Volume(player.volume)]
            }
            Action::Shuffle => {
                player.shuffle = !player.shuffle;
                vec![Effect::Shuffle(player.shuffle)]
            }
            Action::PlayHere if self.output == Some(Output::Nothing) => self.ask_for_headphones(),
            Action::PlayHere => {
                self.taking_over = Some(now);
                player.playback = Playback::Loading;
                self.quiet_since = Some(now);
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
                if self.output == Some(Output::Nothing) {
                    return self.ask_for_headphones();
                }
                self.model.message = None;
                self.model.player.playback = Playback::Loading;
                self.quiet_since = Some(now);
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
                    self.model.view = setup_view(&self.setup, &self.model.places);
                    effects.push(if outdated { Effect::Update } else { Effect::SetUp });
                    effects
                }
            },
            Action::SignIn => {
                self.model.view = setup_view(&Setup::SignIn, &self.model.places);
                vec![Effect::SignIn]
            }
            Action::SaveReport => vec![Effect::SaveReport],
            Action::LookForUpdate => {
                self.model.view = View::Update(Update::Looking);
                vec![Effect::LookForUpdate]
            }
            Action::InstallUpdate(offer) => {
                self.model.view = View::Update(Update::Installing(offer.clone()));
                vec![Effect::InstallUpdate(offer)]
            }
            // Music goes on while the owner reads. Closing Spindle when it is quiet ends it.
            Action::Quit if sounding => {
                self.hidden = true;
                self.visible = false;
                self.model.view = View::Playing;
                vec![Effect::Hide]
            }
            Action::Quit => vec![Effect::Quit],
        }
    }

    /// Whether there is music and a player to control.
    fn has_music(&self) -> bool {
        matches!(self.setup, Setup::Done | Setup::SignIn) && self.model.player.track.is_some()
    }

    /// Whether the controls belong below the Kindle's panel.
    pub fn has_row(&self) -> bool {
        self.has_music() && self.model.player.elsewhere.is_none()
    }

    /// Buttons on the headphones do what the screen would offer, and nothing else.
    fn button(&mut self, button: Button, now: Instant) -> Vec<Effect> {
        if !self.has_music() {
            return Vec::new();
        }
        let player = &self.model.player;
        let action = match button {
            Button::PlayPause if player.elsewhere.is_some() => Action::PlayHere,
            _ if player.elsewhere.is_some() => return Vec::new(),
            Button::PlayPause => Action::PlayPause,
            Button::Next => Action::Next,
            Button::Previous => Action::Previous,
            Button::Louder => Action::Louder,
            Button::Quieter => Action::Quieter,
        };
        self.act(action, now)
    }

    fn ask_for_headphones(&mut self) -> Vec<Effect> {
        self.say("Connect your headphones first");
        vec![Effect::Listen]
    }

    /// Sound never moves to other headphones by surprise: it stops until the owner presses play.
    fn output(&mut self, output: Output, now: Instant) -> Vec<Effect> {
        let before = self.output.replace(output);
        if before == Some(output) {
            return Vec::new();
        }
        let moved = before.is_some_and(|before| before != Output::Nothing);
        let stopped = moved && self.sounding();
        match output {
            Output::Nothing if moved => self.say("Headphones disconnected"),
            Output::Usb if stopped => self.say("Now using the USB-C headphones. Press play."),
            Output::Bluetooth if stopped => self.say("Now using Bluetooth. Press play."),
            _ => self.model.message = None,
        }
        if stopped || (output == Output::Nothing && self.sounding()) {
            return self.pause(now);
        }
        Vec::new()
    }

    fn pause(&mut self, now: Instant) -> Vec<Effect> {
        let player = &mut self.model.player;
        player.position = Some(Position { at: player.elapsed(now), when: now });
        player.playback = Playback::Paused;
        self.playing_there = false;
        self.quiet_since = Some(now);
        vec![Effect::Pause]
    }

    pub fn handle(&mut self, event: Event, now: Instant) -> Vec<Effect> {
        match event {
            Event::Setup(setup) => self.enter(setup, now),
            Event::Engine(event) => {
                let before = self.sounding();
                let effects = self.engine(event, now);
                // Music chosen on a phone is shown, but later songs leave the instructions alone.
                if self.setup == Setup::SignIn && !before && self.sounding() {
                    self.model.view = View::Playing;
                }
                effects
            }
            Event::Kindle(kindle::Event::Output(output)) => self.output(output, now),
            Event::Button(button) => self.button(button, now),
            Event::Update(found) => {
                if self.model.view == View::Update(Update::Looking) {
                    self.model.view = View::Update(match found {
                        Ok(Some(offer)) => Update::Offered(offer),
                        Ok(None) => Update::Newest,
                        Err(reason) => Update::Failed(reason),
                    });
                }
                Vec::new()
            }
            // Otherwise it is installed the next time the owner taps Spindle.
            Event::Updated(result) => {
                if !matches!(self.model.view, View::Update(Update::Installing(_))) {
                    return Vec::new();
                }
                match result {
                    Ok(()) if self.visible => return vec![Effect::Reopen],
                    Ok(()) => self.model.view = View::Playing,
                    Err(reason) => self.model.view = View::Update(Update::Failed(reason)),
                }
                Vec::new()
            }
            Event::Kindle(kindle::Event::Computer(true)) => {
                let mut effects = self.enter(Setup::Computer, now);
                effects.push(self.release());
                effects
            }
            // This also goes on by itself once `setup.txt` has been filled in.
            Event::Kindle(kindle::Event::Computer(false)) => {
                if !matches!(self.setup, Setup::Computer | Setup::Keys) {
                    return Vec::new();
                }
                let mut effects = self.go_on(Setup::Starting, now);
                effects.push(Effect::SetUp);
                effects
            }
            Event::Kindle(kindle::Event::Sleeping) => {
                let effects = self.stay_awake(now);
                if !effects.is_empty() {
                    return effects;
                }
                // Nobody has pulled them out, so this is not the time to say that they are gone.
                if self.output == Some(Output::Usb) {
                    self.output = None;
                }
                vec![Effect::Rest]
            }
            Event::Kindle(kindle::Event::Awake | kindle::Event::NotCharging) => Vec::new(),
            Event::Headphones(trouble) => {
                self.say(match trouble {
                    Trouble::Unpowered => "Your Kindle can’t power these USB-C headphones",
                    Trouble::Silent => {
                        "The USB-C headphones didn’t answer. Plug them in again and press play."
                    }
                    Trouble::Stuck => "Restart your Kindle before you use its USB port again",
                });
                Vec::new()
            }
            Event::NoSound => {
                self.say("No sound. Check that your headphones are connected.");
                self.pause(now)
            }
            Event::Battery { level, charging } => self.battery(level, charging, now),
            Event::Online(online) => {
                let was = std::mem::replace(&mut self.model.online, online);
                if online && !was { self.load_again(now) } else { Vec::new() }
            }
            Event::SignedIn => self.load_again(now),
            Event::Reachable { update } => {
                if self.setup != Setup::Unreachable {
                    return Vec::new();
                }
                let mut effects = self.enter(Setup::Starting, now);
                effects.push(if update { Effect::Update } else { Effect::SetUp });
                effects
            }
            Event::Shelf(shelf, result) => {
                let load = match result {
                    Ok(found) => {
                        self.shelves[shelf as usize] = Some((now, found.clone()));
                        Load::Ready(found)
                    }
                    Err(failure @ (Failure::Expired | Failure::Refused)) => {
                        return self.sign_in(&failure, now);
                    }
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
                    Err(failure @ (Failure::Expired | Failure::Refused)) => {
                        return self.sign_in(&failure, now);
                    }
                    Err(failure) => Load::Failed(explain(&failure)),
                };
                if matches!(&self.model.view, View::Tracks { collection, .. } if collection.uri == uri)
                {
                    self.songs_of = matches!(load, Load::Ready(_)).then_some((now, uri));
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
            Event::Started(Err(failure @ (Failure::Expired | Failure::Refused))) => {
                self.model.player.playback = Playback::Paused;
                self.sign_in(&failure, now)
            }
            Event::Started(Err(failure)) => {
                self.model.player.playback = Playback::Paused;
                self.say(&explain(&failure));
                Vec::new()
            }
            Event::ActiveDevice(name) => {
                if self.model.player.elsewhere.is_some() {
                    self.model.player.elsewhere = Some(name.unwrap_or_default());
                }
                Vec::new()
            }
            Event::SignInReady(ready) => {
                if !ready && self.model.signed_out && matches!(self.model.view, View::Notice(_)) {
                    self.model.view = notice(
                        "The sign-in file couldn’t be saved",
                        "Your Kindle may be full, or still connected to a computer.",
                        Some(("Try again", Action::SignIn)),
                    );
                }
                Vec::new()
            }
            Event::ReportSaved(_) if self.setup == Setup::Computer => Vec::new(),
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

    fn load_again(&mut self, now: Instant) -> Vec<Effect> {
        match (&self.model.view, &self.model.shelf, &self.model.tracks) {
            (View::Library { .. }, Load::Failed(_), _)
            | (View::Tracks { .. }, _, Load::Failed(_)) => self.act(Action::Retry, now),
            _ => Vec::new(),
        }
    }

    fn engine(&mut self, event: engine::Event, now: Instant) -> Vec<Effect> {
        match event {
            // Every start of the player listens on another port, so ask for it each time.
            engine::Event::Account { paired: false, .. } if self.setup == Setup::Computer => {
                Vec::new()
            }
            engine::Event::Account { paired: false, .. } => match self.enter(Setup::Pairing, now) {
                effects if effects.is_empty() => vec![Effect::Pairing(true)],
                effects => effects,
            },
            engine::Event::Account { paired: true, active } => {
                let mut effects = self.active(active, now);
                if matches!(self.setup, Setup::Starting | Setup::Pairing | Setup::Unreachable) {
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
                let player = &mut self.model.player;
                if player.volume_set.is_none_or(|at| now.duration_since(at) >= VOLUME_ANSWER) {
                    player.volume = volume;
                }
                Vec::new()
            }
            engine::Event::Shuffle(on) => {
                self.model.player.shuffle = on;
                Vec::new()
            }
            engine::Event::Refused(_) => {
                self.taking_over = None;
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
            engine::Event::Unreachable => {
                self.model.player.playback = Playback::Stopped;
                self.active = false;
                self.enter(Setup::Unreachable, now)
            }
            engine::Event::Broken => {
                self.model.player.playback = Playback::Stopped;
                self.enter(Setup::Broken, now)
            }
        }
    }

    fn active(&mut self, active: bool, now: Instant) -> Vec<Effect> {
        let was = std::mem::replace(&mut self.active, active);
        let player = &mut self.model.player;
        if active {
            player.elsewhere = None;
            let asked = self.taking_over.take();
            let there = std::mem::take(&mut self.playing_there);
            if self.output == Some(Output::Nothing) && (self.sounding() || there) {
                self.say("Connect your headphones first");
                return self.pause(now);
            }
            if asked.is_some_and(|at| now.duration_since(at) < TAKEOVER_LIMIT) {
                return vec![Effect::Resume];
            }
            if there {
                return self.playback(Playback::Playing, now);
            }
        } else if was && player.track.is_some() {
            player.playback = Playback::Paused;
            player.elsewhere = Some("another device".into());
            self.quiet_since.get_or_insert(now);
            return vec![Effect::FindActiveDevice];
        }
        Vec::new()
    }

    fn playback(&mut self, playback: Playback, now: Instant) -> Vec<Effect> {
        let sounds = matches!(playback, Playback::Playing | Playback::Loading);
        // While loading, the owner has just asked for music here.
        if sounds && !self.active && self.model.player.playback != Playback::Loading {
            return self.plays_elsewhere(playback, now);
        }
        self.playing_there = false;
        self.shows(playback, now);
        if !sounds {
            return Vec::new();
        }
        if self.active && self.output == Some(Output::Nothing) {
            self.say("Connect your headphones first");
            return self.pause(now);
        }
        self.stay_awake(now)
    }

    fn shows(&mut self, playback: Playback, now: Instant) {
        let player = &mut self.model.player;
        if player.playback == Playback::Playing && playback != Playback::Playing {
            player.position = Some(Position { at: player.elapsed(now), when: now });
        } else if player.playback != Playback::Playing
            && playback == Playback::Playing
            && let Some(position) = &mut player.position
        {
            position.when = now;
        }
        let before = std::mem::replace(&mut player.playback, playback);
        if playback != Playback::Playing {
            self.quiet_since.get_or_insert(now);
            return;
        }
        self.quiet_since = None;
        if before != Playback::Playing {
            self.playing_since = Some(now);
        }
    }

    /// Music on another device is left alone. The screen only offers to bring it here.
    fn plays_elsewhere(&mut self, playback: Playback, now: Instant) -> Vec<Effect> {
        self.playing_there = playback == Playback::Playing;
        self.shows(Playback::Paused, now);
        let elsewhere = &mut self.model.player.elsewhere;
        if elsewhere.is_some() {
            return Vec::new();
        }
        *elsewhere = Some("another device".into());
        vec![Effect::FindActiveDevice]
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

    /// Since when nothing was heard. The player can say that it plays and hang.
    fn quiet_from(&self) -> Option<Instant> {
        self.quiet_since.or(match self.sounding() {
            true => self.playing_since.max(self.heard),
            false => None,
        })
    }

    /// Lets go of the player, and with it of everything it has open.
    fn release(&mut self) -> Effect {
        self.model.player.playback = Playback::Stopped;
        self.active = false;
        Effect::Release
    }

    fn may_sleep(&self, now: Instant) -> bool {
        match self.quiet_from() {
            Some(at) => now.duration_since(at) >= self.quiet_limit,
            None => !self.sounding(),
        }
    }

    fn stay_awake(&mut self, now: Instant) -> Vec<Effect> {
        if self.may_sleep(now) {
            return Vec::new();
        }
        self.tended_at = Some(now);
        vec![Effect::StayAwake]
    }

    /// The window has been covered or uncovered. A hidden one stays unseen.
    pub fn seen(&mut self, visible: bool, now: Instant) {
        self.visible = visible && !self.hidden;
        if !self.visible && self.model.player.playback != Playback::Playing {
            self.quiet_since.get_or_insert(now);
        }
    }

    /// Spotify's player costs power even when it is quiet, and unfinished setup tries again or
    /// waits for a phone, so neither goes on behind a book. While a computer is connected, the
    /// Kindle covers the window itself.
    fn unused(&self) -> bool {
        let working =
            matches!(self.setup, Setup::Computer | Setup::Keys | Setup::Download | Setup::Starting);
        self.hidden || (!self.visible && !working)
    }

    pub fn show_again(&mut self) -> Vec<Effect> {
        self.hidden = false;
        self.visible = true;
        vec![Effect::ComeForward]
    }

    /// Called whenever `next_tick` has passed.
    pub fn tick(&mut self, now: Instant) -> Vec<Effect> {
        if self.unused() && self.may_sleep(now) {
            return vec![Effect::Quit];
        }
        if self.pairing_since.is_some_and(|at| now.duration_since(at) >= self.quiet_limit) {
            let mut effects = self.enter(
                Setup::Failed(
                    "Spindle wasn’t chosen in the Spotify app for a while. Press Try again, then \
                     choose it there."
                        .into(),
                ),
                now,
            );
            effects.push(self.release());
            return effects;
        }
        match self.tended_at {
            Some(at) if now.duration_since(at) < self.quiet_tick => Vec::new(),
            _ => self.stay_awake(now),
        }
    }

    /// When the screen or the Kindle next needs attention without anything having happened.
    pub fn next_tick(&self, now: Instant) -> Option<Duration> {
        let volume = self.model.player.volume_shown(now).filter(|_| self.visible);
        match (self.next_need(now), volume) {
            (Some(need), Some(volume)) => Some(need.min(volume)),
            (need, volume) => need.or(volume),
        }
    }

    fn next_need(&self, now: Instant) -> Option<Duration> {
        let left = |at: Instant| self.quiet_limit.saturating_sub(now.duration_since(at));
        let pairing = self.pairing_since.map(left);
        if self.may_sleep(now) {
            let lost = (self.visible && !self.model.online).then_some(self.quiet_tick);
            return match self.unused() {
                true => Some(Duration::ZERO),
                false => pairing.or(lost),
            };
        }
        let mut wait = pairing.unwrap_or(self.quiet_tick).min(self.quiet_tick);
        if let Some(at) = self.quiet_from() {
            wait = wait.min(left(at));
        }
        let player = &self.model.player;
        if player.playback == Playback::Playing && self.visible {
            let into = player.elapsed(now).as_millis() % TICK.as_millis();
            let next = TICK - Duration::from_millis(into as u64) + Duration::from_millis(5);
            wait = wait.min(next.max(SHORTEST_TICK));
        }
        Some(wait)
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
        app.handle(output(Output::Bluetooth), now);
        app.handle(Event::Engine(E::Track(Some(song("a")))), now);
        app.handle(Event::Engine(E::Playback(Playback::Playing)), now);
        app
    }

    fn output(output: Output) -> Event {
        Event::Kindle(kindle::Event::Output(output))
    }

    fn seconds(count: u64) -> Duration {
        Duration::from_secs(count)
    }

    #[test]
    fn losing_headphones_pauses_and_never_restarts_by_itself() {
        let now = Instant::now();
        let mut app = playing(now);
        assert_eq!(app.handle(output(Output::Nothing), now), [Effect::Pause]);
        assert_eq!(app.model.message.as_deref(), Some("Headphones disconnected"));
        assert_eq!(app.act(Action::PlayPause, now), [Effect::Listen]);
        // Starting from a phone must not play into nothing either.
        assert_eq!(app.handle(Event::Engine(E::Playback(Playback::Playing)), now), [Effect::Pause]);
        assert_eq!(app.handle(output(Output::Bluetooth), now), []);
        assert_eq!(app.act(Action::PlayPause, now), [Effect::Resume]);
    }

    #[test]
    fn sound_never_moves_to_other_headphones_by_surprise() {
        let now = Instant::now();
        for (first, second) in [(Output::Usb, Output::Bluetooth), (Output::Bluetooth, Output::Usb)]
        {
            let mut app = playing(now);
            app.output = Some(first);
            assert_eq!(app.handle(output(first), now), [], "nothing changed");
            assert_eq!(app.handle(output(second), now), [Effect::Pause]);
            assert!(app.model.message.is_some());
            assert_eq!(app.act(Action::PlayPause, now), [Effect::Resume]);
        }
    }

    #[test]
    fn a_connected_computer_gets_the_drive_and_music_returns_afterwards() {
        let now = Instant::now();
        let mut app = playing(now);
        let computer = |connected| Event::Kindle(kindle::Event::Computer(connected));
        assert_eq!(app.handle(computer(false), now), []);
        assert_eq!(app.handle(computer(true), now), [Effect::Release]);
        assert!(!app.sounding());
        assert_eq!(app.handle(computer(false), now), [Effect::SetUp]);
        app.handle(Event::Setup(Setup::Keys), now);
        assert_eq!(app.handle(computer(false), now), [Effect::SetUp]);
    }

    #[test]
    fn stays_awake_while_playing_and_for_ten_minutes_after() {
        let now = Instant::now();
        let mut app = playing(now);
        let sleeping = || Event::Kindle(kindle::Event::Sleeping);
        app.heard = Some(now + seconds(9179));
        assert_eq!(app.handle(sleeping(), now + seconds(9000)), [Effect::StayAwake]);
        assert_eq!(app.tick(now + seconds(9001)), []);
        assert_eq!(app.tick(now + seconds(9180)), [Effect::StayAwake]);
        let paused = now + seconds(9300);
        app.act(Action::PlayPause, paused);
        app.handle(Event::Engine(E::Playback(Playback::Paused)), paused + seconds(1));
        assert_eq!(app.handle(sleeping(), paused + seconds(599)), [Effect::StayAwake]);
        assert_eq!(app.handle(sleeping(), paused + seconds(600)), [Effect::Rest]);
        assert_eq!(app.next_tick(paused + seconds(600)), None);
    }

    #[test]
    fn a_player_that_plays_without_sound_does_not_keep_the_kindle_awake() {
        let now = Instant::now();
        let mut app = playing(now);
        app.heard = Some(now + seconds(50));
        assert_eq!(app.next_tick(now + seconds(645)), Some(seconds(5)));
        assert_ne!(app.handle(Event::Kindle(kindle::Event::Sleeping), now + seconds(649)), []);
        assert_eq!(
            app.handle(Event::Kindle(kindle::Event::Sleeping), now + seconds(650)),
            [Effect::Rest]
        );
        app.seen(false, now + seconds(651));
        assert_eq!(app.tick(now + seconds(651)), [Effect::Quit]);
    }

    #[test]
    fn a_lost_connection_is_looked_for_while_the_window_is_shown() {
        let now = Instant::now();
        let mut app = App::new();
        app.handle(Event::Setup(Setup::Unreachable), now);
        app.handle(Event::Online(false), now);
        assert_eq!(app.next_tick(now), Some(QUIET_TICK));
        app.handle(Event::Online(true), now);
        assert_eq!(app.next_tick(now), None);
    }

    #[test]
    fn usb_headphones_are_let_go_before_sleep_without_a_message() {
        let now = Instant::now();
        let mut app = App::new();
        let connected = |output| Event::Kindle(kindle::Event::Output(output));
        app.handle(connected(Output::Usb), now);
        assert_eq!(app.handle(Event::Kindle(kindle::Event::Sleeping), now), [Effect::Rest]);
        assert_eq!(app.output, None);
        app.handle(connected(Output::Nothing), now);
        assert_eq!(app.model.message, None);
        app.handle(connected(Output::Bluetooth), now);
        assert_eq!(app.handle(Event::Kindle(kindle::Event::Sleeping), now), [Effect::Rest]);
        assert_eq!(app.output, Some(Output::Bluetooth));
    }

    #[test]
    fn waiting_for_a_lost_connection_does_not_empty_the_battery() {
        let now = Instant::now();
        let mut app = playing(now);
        app.handle(Event::Engine(E::Playback(Playback::Loading)), now);
        let sleeping = || Event::Kindle(kindle::Event::Sleeping);
        assert_eq!(app.handle(sleeping(), now + seconds(599)), [Effect::StayAwake]);
        assert_eq!(app.handle(sleeping(), now + seconds(600)), [Effect::Rest]);
        assert_eq!(app.act(Action::PlayPause, now + seconds(700)), [Effect::Pause]);
        assert_eq!(app.act(Action::PlayPause, now + seconds(1500)), [Effect::Resume]);
        assert_eq!(app.handle(sleeping(), now + seconds(1501)), [Effect::StayAwake]);
    }

    #[test]
    fn closing_keeps_the_music_and_ends_ten_minutes_after_it_stops() {
        let now = Instant::now();
        let mut app = playing(now);
        assert_eq!(app.act(Action::Quit, now), [Effect::Hide]);
        assert_eq!(app.show_again(), [Effect::ComeForward]);
        app.act(Action::Quit, now);
        assert_eq!(app.handle(output(Output::Nothing), now), [Effect::Pause]);
        assert_eq!(app.next_tick(now + seconds(500)), Some(seconds(100)));
        assert_ne!(app.tick(now + seconds(599)), [Effect::Quit]);
        assert_eq!(app.tick(now + seconds(600)), [Effect::Quit]);
        let mut quiet = App::new();
        assert_eq!(quiet.act(Action::Quit, now), [Effect::Quit]);
    }

    #[test]
    fn a_quiet_player_does_not_stay_behind_a_book() {
        let now = Instant::now();
        let mut app = playing(now);
        app.seen(false, now);
        app.heard = Some(now + seconds(8999));
        assert_eq!(app.tick(now + seconds(9000)), [Effect::StayAwake], "music while reading");
        let paused = now + seconds(9001);
        app.handle(Event::Engine(E::Playback(Playback::Paused)), paused);
        assert_ne!(app.tick(paused + seconds(599)), [Effect::Quit]);
        assert_eq!(app.tick(paused + seconds(600)), [Effect::Quit]);
        for (setup, ends) in [(Setup::SignIn, true), (Setup::Computer, false)] {
            let mut waiting = App::new();
            waiting.handle(Event::Setup(setup), now);
            waiting.seen(false, now);
            assert_eq!(waiting.tick(now + seconds(700)) == [Effect::Quit], ends);
            assert_eq!(waiting.next_tick(now + seconds(700)), ends.then_some(Duration::ZERO));
        }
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
        // Being chosen on a phone much later is not an answer to that tap.
        app.handle(Event::Engine(E::Active(false)), now);
        app.act(Action::PlayHere, now);
        assert_eq!(app.handle(Event::Engine(E::Active(true)), now + seconds(31)), []);
    }

    #[test]
    fn a_computer_keeps_the_screen_until_it_is_gone() {
        let now = Instant::now();
        let mut app = App::new();
        app.handle(Event::Kindle(kindle::Event::Computer(true)), now);
        for setup in [Setup::Keys, Setup::Download, Setup::Starting, Setup::Unreachable] {
            assert_eq!(app.handle(Event::Setup(setup), now), []);
            assert_eq!(title(&app), "Connected to a computer");
        }
        assert_eq!(app.handle(Event::Engine(E::Expired), now), []);
        let gone = app.handle(Event::Kindle(kindle::Event::Computer(false)), now);
        assert_eq!(gone, [Effect::SetUp]);
    }

    #[test]
    fn no_other_device_is_named_when_none_plays() {
        let now = Instant::now();
        let mut app = playing(now);
        app.handle(Event::Engine(E::Account { paired: true, active: false }), now);
        app.handle(Event::ActiveDevice(None), now);
        assert_eq!(app.model.player.elsewhere.as_deref(), Some(""));
        assert_eq!(app.act(Action::PlayHere, now), [Effect::Activate]);
    }

    #[test]
    fn music_on_another_device_is_left_alone() {
        let now = Instant::now();
        let mut app = App::new();
        app.handle(Event::Engine(E::Account { paired: true, active: false }), now);
        app.handle(output(Output::Nothing), now);
        app.handle(Event::Engine(E::Track(Some(song("a")))), now);
        let started = Event::Engine(E::Playback(Playback::Playing));
        assert_eq!(app.handle(started, now), [Effect::FindActiveDevice]);
        assert!(app.model.player.elsewhere.is_some());
        let again = Event::Engine(E::Playback(Playback::Playing));
        assert_eq!(app.handle(again, now), []);
        // The music is moved here from the phone, which has no headphones to play to.
        assert_eq!(app.handle(Event::Engine(E::Active(true)), now), [Effect::Pause]);
    }

    fn title(app: &App) -> &str {
        let View::Notice(notice) = &app.model.view else { return "" };
        &notice.title
    }

    fn library() -> Action {
        Action::Show(View::Library { shelf: Shelf::Playlists, page: 0 })
    }

    #[test]
    fn an_expired_sign_in_asks_again_and_keeps_the_music() {
        let now = Instant::now();
        let mut app = playing(now);
        let expired = || Event::Shelf(Shelf::Playlists, Err(Failure::Expired));
        assert_eq!(app.handle(expired(), now), [Effect::SignIn]);
        assert!(title(&app).starts_with("Sign in") && app.sounding() && app.model.signed_out);
        assert_eq!(app.handle(expired(), now), [], "a late reply");
        // The next song does not take the instructions away.
        app.handle(Event::Engine(E::Track(Some(song("b")))), now);
        app.handle(Event::Engine(E::Playback(Playback::Playing)), now);
        assert!(title(&app).starts_with("Sign in"));
        // The computer brings the code back.
        app.handle(Event::Kindle(kindle::Event::Computer(true)), now);
        assert!(!app.model.signed_out);
        assert_eq!(app.handle(Event::Kindle(kindle::Event::Computer(false)), now), [Effect::SetUp]);
        let ready = Event::Engine(E::Account { paired: true, active: false });
        assert_eq!(app.handle(ready, now), [Effect::LoadShelf(Shelf::Playlists)]);
        app.handle(Event::Shelf(Shelf::Playlists, Err(Failure::Refused)), now);
        assert_eq!(title(&app), "Sign-in didn’t finish");
    }

    #[test]
    fn music_from_a_phone_can_be_used_without_signing_in() {
        let now = Instant::now();
        let mut app = App::new();
        app.handle(Event::Engine(E::Account { paired: true, active: false }), now);
        app.handle(output(Output::Bluetooth), now);
        app.handle(Event::Shelf(Shelf::Playlists, Err(Failure::Expired)), now);
        app.handle(Event::Engine(E::Active(true)), now);
        app.handle(Event::Engine(E::Playback(Playback::Playing)), now);
        assert!(title(&app).starts_with("Sign in"), "there is nothing to show yet");
        app.handle(Event::Engine(E::Track(Some(song("a")))), now);
        assert!(app.model.view == View::Playing);
        assert_eq!(app.act(Action::PlayPause, now), [Effect::Pause]);
        assert_eq!(app.act(library(), now), [Effect::SignIn]);
        assert!(title(&app).starts_with("Sign in"));
        assert_eq!(app.act(Action::Show(View::Playing), now), []);
        assert!(app.model.view == View::Playing);
    }

    #[test]
    fn setup_goes_on_once_spotify_can_be_reached() {
        let now = Instant::now();
        for (update, effect) in [(false, Effect::SetUp), (true, Effect::Update)] {
            let mut app = App::new();
            assert_eq!(app.handle(Event::Reachable { update }, now), [], "nothing waited");
            app.handle(Event::Setup(Setup::Unreachable), now);
            assert_eq!(title(&app), "Waiting for Spotify");
            assert_eq!(app.handle(Event::Reachable { update }, now), [effect]);
            assert_eq!(title(&app), "Starting");
        }
        let mut app = playing(now);
        assert_eq!(app.handle(Event::SignedIn, now), [], "the library is still loading");
        let failed = Err(Failure::Network("Spindle can’t reach Spotify.".into()));
        app.handle(Event::Shelf(Shelf::Playlists, failed), now);
        assert_eq!(app.handle(Event::SignedIn, now), [Effect::LoadShelf(Shelf::Playlists)]);
    }

    #[test]
    fn a_sign_in_file_that_cannot_be_saved_is_explained() {
        let now = Instant::now();
        let mut app = App::new();
        app.handle(Event::Setup(Setup::SignIn), now);
        app.handle(Event::SignInReady(true), now);
        assert!(title(&app).starts_with("Sign in"));
        app.handle(Event::SignInReady(false), now);
        assert!(title(&app).starts_with("The sign-in file"));
        assert_eq!(app.act(Action::SignIn, now), [Effect::SignIn]);
        assert!(title(&app).starts_with("Sign in"));
        app.model.view = View::Playing;
        app.handle(Event::SignInReady(false), now);
        assert!(app.model.view == View::Playing, "music on screen was replaced");
        app.handle(Event::Setup(Setup::Computer), now);
        app.handle(Event::SignInReady(false), now);
        assert_eq!(title(&app), "Connected to a computer");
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
    fn the_library_opens_where_it_was_left() {
        let now = Instant::now();
        let mut app = playing(now);
        let collection =
            |name: &str| Collection { uri: format!("spotify:{name}"), ..Collection::default() };
        let tracks = |name: &str, page| View::Tracks { collection: collection(name), page };
        let mut show = |view: View| {
            let effects = app.act(Action::Show(view.clone()), now);
            assert!(app.model.view == view);
            (app.model.places.clone(), effects)
        };
        show(View::Library { shelf: Shelf::Playlists, page: 2 });
        show(View::Library { shelf: Shelf::Albums, page: 1 });
        show(tracks("a", 0));
        let (places, _) = show(tracks("a", 3));
        assert!(places.last_shelf() == View::Library { shelf: Shelf::Albums, page: 1 });
        assert!(
            places.shelf(Shelf::Playlists) == View::Library { shelf: Shelf::Playlists, page: 2 }
        );
        assert!(places.shelf(Shelf::Recent) == View::Library { shelf: Shelf::Recent, page: 0 });
        assert!(show(View::Playing).0.last() == tracks("a", 3), "the open album was forgotten");
        let (places, _) = show(places.last_shelf());
        assert!(places.last() == places.last_shelf());
        assert!(places.tracks(&collection("a")) == tracks("a", 3));
        assert!(places.tracks(&collection("b")) == tracks("b", 0));
        let (places, _) = show(tracks("a", 0));
        assert!(places.tracks(&collection("a")) == tracks("a", 0), "the first page was not kept");
    }

    #[test]
    fn an_update_waits_for_the_owner() {
        let now = Instant::now();
        let mut app = playing(now);
        let offer = Offer::example("9.0.0");
        let update = |update| View::Update(update);
        assert_eq!(app.act(Action::LookForUpdate, now), [Effect::LookForUpdate]);
        assert_eq!(app.handle(Event::Update(Ok(Some(offer.clone()))), now), []);
        assert!(app.model.view == update(Update::Offered(offer.clone())) && app.sounding());
        let install = || Action::InstallUpdate(offer.clone());
        assert_eq!(app.act(install(), now), [Effect::InstallUpdate(offer.clone())]);
        app.handle(Event::Update(Ok(None)), now);
        assert!(app.model.view == update(Update::Installing(offer.clone())), "a late answer");
        assert_eq!(app.handle(Event::Updated(Ok(())), now), [Effect::Reopen]);

        app.act(install(), now);
        app.handle(Event::Updated(Err("No.".into())), now);
        assert!(app.model.view == update(Update::Failed("No.".into())));

        app.act(install(), now);
        app.act(Action::Show(View::Playing), now);
        assert_eq!(app.handle(Event::Updated(Ok(())), now), [], "the owner had gone on");
        app.act(install(), now);
        app.seen(false, now);
        assert_eq!(app.handle(Event::Updated(Ok(())), now), [], "music stopped behind a book");
        app.handle(Event::Update(Ok(None)), now);
        assert!(app.model.view == View::Playing);
    }

    #[test]
    fn songs_already_loaded_are_shown_at_once() {
        let now = Instant::now();
        let mut app = playing(now);
        let collection = |name: &str| Collection { uri: name.into(), ..Collection::default() };
        let open =
            |name: &str| Action::Show(View::Tracks { collection: collection(name), page: 0 });
        let load = |name: &str| [Effect::LoadTracks(collection(name))];
        assert_eq!(app.act(open("a"), now), load("a"));
        app.handle(Event::Tracks("a".into(), Ok(vec![song("x")])), now);
        app.act(Action::Show(View::Playing), now);
        assert_eq!(app.act(open("a"), now), []);
        assert_eq!(app.model.tracks, Load::Ready(vec![song("x")]));
        assert_eq!(app.act(open("b"), now), load("b"));
        assert_eq!(app.model.tracks, Load::Waiting, "songs of another album were shown");
        assert_eq!(app.act(open("a"), now), load("a"));
        app.handle(Event::Tracks("a".into(), Ok(vec![song("x")])), now);
        app.act(Action::Show(View::Playing), now);
        assert_eq!(app.act(open("a"), now + seconds(700)), load("a"));
    }

    #[test]
    fn buttons_on_the_cord_do_what_the_screen_offers() {
        let now = Instant::now();
        let mut app = playing(now);
        let press = |app: &mut App, button| app.handle(Event::Button(button), now);
        app.act(Action::Quit, now);
        assert_eq!(press(&mut app, Button::PlayPause), [Effect::Pause]);
        assert_eq!(press(&mut app, Button::PlayPause), [Effect::Resume]);
        assert_eq!(press(&mut app, Button::Louder), [Effect::Volume(5)]);
        assert_eq!(press(&mut app, Button::Quieter), [Effect::Volume(0)]);
        assert_eq!(press(&mut app, Button::Next), [Effect::Next]);
        assert_eq!(press(&mut app, Button::Previous), [Effect::Previous]);
        assert!(!app.visible, "a button brought the window back");

        app.handle(Event::Engine(E::Active(false)), now);
        assert_eq!(press(&mut app, Button::Louder), []);
        assert_eq!(press(&mut app, Button::PlayPause), [Effect::Activate]);

        let mut quiet = playing(now);
        quiet.handle(Event::Engine(E::Track(None)), now);
        assert_eq!(press(&mut quiet, Button::PlayPause), []);
        let mut broken = playing(now);
        broken.handle(Event::Engine(E::Broken), now);
        assert_eq!(press(&mut broken, Button::PlayPause), []);
    }

    #[test]
    fn the_row_is_only_for_music_here() {
        let now = Instant::now();
        assert!(!App::new().has_row(), "nothing to control");
        let mut app = playing(now);
        assert!(app.has_row());
        app.handle(Event::Engine(E::Active(false)), now);
        assert!(!app.has_row(), "another device plays");
        for gone in [E::Track(None), E::Broken, E::Unreachable] {
            let mut app = playing(now);
            app.handle(Event::Engine(gone), now);
            assert!(!app.has_row());
        }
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
        assert_eq!(app.handle(account(false), now), [Effect::Pairing(true)], "a new port");
        let done = [Effect::LoadShelf(Shelf::Playlists), Effect::Pairing(false)];
        assert_eq!(app.handle(account(true), now), done);
        app.handle(account(false), now);
        let broken = app.handle(Event::Engine(E::Broken), now);
        assert_eq!(broken, [Effect::Pairing(false)], "left open after giving up");
    }

    #[test]
    fn a_new_volume_is_shown_for_a_moment() {
        let now = Instant::now();
        let mut app = playing(now);
        app.handle(Event::Engine(E::Volume(30)), now);
        assert_eq!(app.model.player.volume_shown(now), None, "nobody touched it");
        assert_eq!(app.act(Action::Louder, now), [Effect::Volume(35)]);
        assert_eq!(app.act(Action::Louder, now), [Effect::Volume(40)]);
        app.handle(Event::Engine(E::Volume(35)), now);
        assert_eq!(app.act(Action::Louder, now), [Effect::Volume(45)], "a late answer undid a tap");
        app.act(Action::PlayPause, now);
        app.handle(Event::Engine(E::Playback(Playback::Paused)), now);
        assert!(app.next_tick(now).unwrap() <= seconds(4), "it would stay on screen");
        assert_eq!(app.model.player.volume_shown(now + seconds(4)), None);
        assert!(app.next_tick(now + seconds(4)).is_none_or(|wait| wait > seconds(4)));
        app.handle(Event::Engine(E::Volume(60)), now + seconds(2));
        assert_eq!(app.model.player.volume, 60, "changed on the phone");
    }

    #[test]
    fn progress_is_redrawn_at_most_every_ten_seconds() {
        let now = Instant::now();
        let mut app = playing(now);
        app.handle(Event::Engine(E::Position(seconds(13), Playback::Playing)), now);
        let wait = app.next_tick(now).unwrap();
        assert!(wait > seconds(7) && wait < Duration::from_millis(7100), "{wait:?}");
        // Nobody sees the progress of a hidden window, and a finished song has none.
        app.visible = false;
        assert_eq!(app.next_tick(now), Some(QUIET_TICK));
        app.visible = true;
        let end = E::Position(Duration::from_millis(199_999), Playback::Playing);
        app.handle(Event::Engine(end), now);
        assert!(app.next_tick(now + seconds(60)).unwrap() >= seconds(1));
    }
}

#[cfg(test)]
#[path = "explore.rs"]
mod explore;
