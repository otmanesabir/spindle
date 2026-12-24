//! Carries out what `app` decides: threads, processes, the network and the screen.

use crate::app::{App, Effect, Event, Setup};
use crate::audio::{self, Output};
use crate::buttons;
use crate::draw::{self, BLACK, Canvas, Fonts, Rect};
use crate::engine::{self, DEVICE_NAME, Engine, Paths};
use crate::http::{self, Method, Request};
use crate::kindle::{self, Changes, Watcher};
use crate::model::{Action, View};
use crate::oauth::{self, Failure};
use crate::panel::{self, Panel};
use crate::port::{self, Ask, Port};
use crate::report::note;
use crate::settings::{self, Account, Folder};
use crate::spotify::Spotify;
use crate::ui::{self, Screen};
use crate::update;
use crate::x11::{self, Window};
use crate::{control, install, jpeg, report};
use std::ffi::c_void;
use std::io::{self, Read};
use std::os::fd::IntoRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// The Kindle's window manager reads this: an application window without any toolbar.
const TITLE: &str = "L:A_N:application_PC:N_ID:com.github.otmanesabir.spindle";
/// How long to leave the Kindle's windows alone after a failure.
const WATCH_AGAIN: Duration = Duration::from_secs(60);
const BATTERY_EVERY: Duration = Duration::from_secs(180);
/// How often Spindle looks whether Spotify can be reached again.
const NEXT_TRY: Duration = Duration::from_secs(5);
const FLASH: Duration = Duration::from_millis(120);

enum Message {
    App(Event),
    /// From the Kindle's own services.
    Kindle(kindle::Event),
    /// From the player that was started as the given one.
    Engine(u32, engine::Event),
    Window(x11::Event),
    /// The Kindle's own panel has opened, changed or closed.
    Panel(Option<Panel>),
    /// From the row that was opened as the given one.
    Row(u32, x11::Event),
    Control(control::Request),
    Stop,
}

type Job = Box<dyn FnOnce() + Send>;

/// A thread that does slow things one after another.
struct Worker(Sender<Job>);

impl Worker {
    fn start(name: &str) -> io::Result<Self> {
        let (jobs, waiting) = channel::<Job>();
        thread::Builder::new().name(name.into()).spawn(move || {
            for job in waiting {
                job();
            }
        })?;
        Ok(Self(jobs))
    }

    fn run(&self, job: impl FnOnce() + Send + 'static) {
        let _ = self.0.send(Box::new(job));
    }
}

pub struct Places {
    pub paths: Paths,
    pub folder: Folder,
    /// The folder the owner sees when the Kindle is connected to a computer.
    pub drive: PathBuf,
}

impl Places {
    pub fn update(&self) -> update::Update {
        update::Update { home: self.folder.path(""), drive: self.drive.clone() }
    }
}

/// What the threads share.
struct Shared {
    places: Places,
    engine: Mutex<Option<Arc<Engine>>>,
    spotify: Mutex<Option<Spotify>>,
    changes: Mutex<Changes>,
    /// Counts the players started, so nothing an earlier one still says is taken for the new one.
    player: AtomicU32,
    /// Whether the pairing ports are wanted. One that could not be closed is tried again.
    pairing: AtomicBool,
    /// A computer has the drive.
    computer: AtomicBool,
    events: Sender<Message>,
    port: Sender<Ask>,
}

impl Shared {
    fn send(&self, event: Event) {
        let _ = self.events.send(Message::App(event));
    }

    fn ask_port(&self, ask: Ask) {
        let _ = self.port.send(ask);
    }

    fn engine(&self) -> Option<Arc<Engine>> {
        self.engine.lock().unwrap().clone()
    }

    fn with_spotify<T>(
        &self,
        job: impl FnOnce(&mut Spotify) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        job(self.spotify.lock().unwrap().as_mut().ok_or(Failure::Expired)?)
    }
}

pub fn changes(folder: &Folder) -> Changes {
    let mut changes = Changes::open(folder.path("changes"));
    if port::left_turned() {
        changes.found(kindle::Change::Host);
    }
    changes
}

pub fn run(places: Places) -> io::Result<()> {
    let (events, received) = channel();
    stop_on_signals(events.clone())?;
    let asked = events.clone();
    control::listen(&places.folder.path("control.socket"), move |request| {
        let _ = asked.send(Message::Control(request));
    })?;
    let mut changes = changes(&places.folder);
    changes.undo(|_| true);
    let output = match std::env::var_os("SPINDLE_SOUND_FILE") {
        Some(file) => Output::File(file.into()),
        None => Output::Kindle,
    };
    let (silence, silent) = channel();
    audio::listen(&places.paths.socket, output, silence)?;
    let (window, mut input) = x11::open(TITLE)?;
    let (port, asks) = channel();
    let shared = Arc::new(Shared {
        places,
        engine: Mutex::default(),
        spotify: Mutex::default(),
        changes: Mutex::new(changes),
        pairing: AtomicBool::new(false),
        computer: AtomicBool::new(false),
        player: AtomicU32::new(0),
        events: events.clone(),
        port,
    });
    let sender = events.clone();
    thread::spawn(move || {
        while let Ok(event) = input.next() {
            if sender.send(Message::Window(event)).is_err() {
                return;
            }
        }
        let _ = sender.send(Message::Stop);
    });
    let sound = shared.clone();
    thread::spawn(move || {
        for _ in silent {
            sound.send(Event::NoSound);
            sound.ask_port(Ask::Check);
        }
    });
    let headphones = shared.clone();
    thread::Builder::new().name("port".into()).spawn(move || watch_port(&headphones, &asks))?;
    let panels = events.clone();
    thread::Builder::new().name("panel".into()).spawn(move || {
        let tell = |panel| {
            let _ = panels.send(Message::Panel(panel));
        };
        while let Err(error) = panel::watch(tell) {
            note(&format!("the Kindle's panel is not watched: {error}"));
            tell(None);
            thread::sleep(WATCH_AGAIN);
        }
    })?;
    let watcher = Watcher::start(&events, Message::Kindle);

    let mut runner = Runner {
        app: App::new(),
        screen: None,
        artwork: None,
        pressed: None,
        panel: None,
        row: None,
        rows: 0,
        askers: Vec::new(),
        fonts: Fonts::new(),
        device: Worker::start("device")?,
        library: Worker::start("library")?,
        pictures: Worker::start("pictures")?,
        checked: None,
        battery_every: BATTERY_EVERY,
        window,
        shared: shared.clone(),
    };
    runner.app.model.updates = shared.places.update().allowed();
    #[cfg(debug_assertions)]
    {
        let seconds = |name| std::env::var(name).ok()?.parse().ok().map(Duration::from_secs);
        if let Some(limit) = seconds("SPINDLE_TEST_QUIET") {
            runner.app.quiet_limit = limit;
        }
        if let Some(every) = seconds("SPINDLE_TEST_TEND") {
            (runner.app.quiet_tick, runner.battery_every) = (every, every);
        }
    }
    let result = match runner.begin() {
        true => runner.work(&received),
        false => Ok(()),
    };
    // Cleaning up takes a while, and nothing would answer a tap.
    runner.row = None;
    drop(watcher);
    if let Some(engine) = shared.engine.lock().unwrap().take() {
        engine.stop();
    }
    shared.changes.lock().unwrap().undo(|change| !change.is_port());
    let port = port::finish();
    let mut changes = shared.changes.lock().unwrap();
    changes.undo(|change| port || !change.is_port());
    // Stays locked, so that nothing is changed any more.
    std::mem::forget(changes);
    let _ = std::fs::remove_file(&shared.places.paths.socket);
    let _ = std::fs::remove_file(shared.places.folder.path("control.socket"));
    note("stopped");
    result
}

/// Spindle's controls below the Kindle's panel. They are a window of their own.
struct Row {
    window: Window,
    panel: Panel,
    /// The screen forgets what is drawn before it asks for it.
    asked: bool,
    screen: Option<Screen>,
    pressed: Option<(Rect, Action)>,
}

struct Runner {
    app: App,
    window: Window,
    screen: Option<Screen>,
    /// The artwork on screen, to notice when a new song needs a clean redraw.
    artwork: Option<usize>,
    pressed: Option<(Rect, Action)>,
    panel: Option<Panel>,
    row: Option<Row>,
    /// Counts the rows opened, so a tap on an earlier one is not taken for one on the new one.
    rows: u32,
    /// Taps on the Spindle book, which wait for as long as the window is shown.
    askers: Vec<UnixStream>,
    fonts: Fonts,
    device: Worker,
    library: Worker,
    pictures: Worker,
    checked: Option<Instant>,
    battery_every: Duration,
    shared: Arc<Shared>,
}

impl Runner {
    fn begin(&mut self) -> bool {
        let shared = self.shared.clone();
        self.device.run(move || {
            let output = kindle::output();
            if let Some(output) = output {
                shared.send(Event::Kindle(kindle::Event::Output(output)));
            }
            if output != Some(kindle::Output::Usb) {
                listen(&shared);
            }
            shared.ask_port(Ask::Look);
        });
        self.perform(vec![Effect::SetUp])
    }

    fn work(&mut self, received: &Receiver<Message>) -> io::Result<()> {
        loop {
            self.draw()?;
            self.draw_row();
            self.app.heard = Some(audio::heard());
            let wait = self.app.next_tick(Instant::now());
            let first = match wait.map(|wait| received.recv_timeout(wait)) {
                None => received.recv().map_err(io::Error::other)?,
                Some(Ok(message)) => message,
                Some(Err(RecvTimeoutError::Timeout)) => {
                    self.check_device();
                    if !self.tick() {
                        return Ok(());
                    }
                    continue;
                }
                Some(Err(error)) => return Err(io::Error::other(error)),
            };
            for message in std::iter::once(first).chain(received.try_iter()) {
                if !self.take(message) {
                    return Ok(());
                }
            }
            // Messages that keep coming must not put this off for ever.
            if wait.is_some() {
                if self.battery_due() {
                    self.check_device();
                }
                if !self.tick() {
                    return Ok(());
                }
            }
        }
    }

    /// Returns false when it is time to stop.
    fn tick(&mut self) -> bool {
        self.app.heard = Some(audio::heard());
        let effects = self.app.tick(Instant::now());
        self.perform(effects)
    }

    /// Returns false when it is time to stop.
    fn take(&mut self, message: Message) -> bool {
        let now = Instant::now();
        self.app.heard = Some(audio::heard());
        let effects = match message {
            Message::Stop | Message::Window(x11::Event::Close) => return false,
            Message::Control(control::Request::Stop(asker)) => {
                self.askers.push(asker);
                return false;
            }
            Message::Control(control::Request::Show(asker)) => {
                self.askers.retain(control::waits);
                self.askers.push(asker);
                self.app.show_again()
            }
            Message::App(event) => self.app.handle(event, now),
            Message::Kindle(event) => {
                if let kindle::Event::Computer(connected) = event {
                    self.shared.computer.store(connected, SeqCst);
                    // The installer may have changed it.
                    self.app.model.updates = self.shared.places.update().allowed();
                }
                if let Some(ask) = about_port(event) {
                    self.shared.ask_port(ask);
                }
                self.app.handle(Event::Kindle(event), now)
            }
            Message::Engine(player, event) if player == self.shared.player.load(SeqCst) => {
                self.app.handle(Event::Engine(event), now)
            }
            Message::Engine(..) => Vec::new(),
            Message::Window(x11::Event::Resize(width, height)) => {
                (self.window.width, self.window.height) = (width, height);
                Vec::new()
            }
            Message::Window(x11::Event::Redraw) => {
                self.screen = None;
                Vec::new()
            }
            Message::Window(x11::Event::Visible(visible)) => {
                self.app.seen(visible, now);
                Vec::new()
            }
            Message::Panel(panel) => {
                self.panel = panel;
                Vec::new()
            }
            Message::Row(row, event) if row == self.rows => self.touch_row(event, now),
            Message::Row(..) => Vec::new(),
            Message::Window(x11::Event::Press(x, y)) => {
                self.press(x, y);
                Vec::new()
            }
            Message::Window(x11::Event::Release(x, y)) => match self.pressed.take() {
                Some((area, action)) => {
                    self.highlight(&action, area);
                    if !area.contains(x, y) {
                        return true;
                    }
                    self.app.act(action, now)
                }
                None => Vec::new(),
            },
        };
        self.perform(effects)
    }

    fn press(&mut self, x: i32, y: i32) {
        let hit = self.screen.as_ref().and_then(|screen| screen.hit(x, y));
        if let Some((area, action)) = hit.map(|target| (target.area, target.action.clone())) {
            self.highlight(&action, area);
            self.pressed = Some((area, action));
        }
    }

    /// Inverts what is being touched at once, before anything slower happens.
    fn highlight(&mut self, action: &Action, area: Rect) {
        if let Some(screen) = &mut self.screen
            && !matches!(action, Action::Seek(_))
        {
            screen.canvas.invert(area);
            let _ = self.window.show(&screen.canvas, area);
        }
    }

    fn touch_row(&mut self, event: x11::Event, now: Instant) -> Vec<Effect> {
        let Some(row) = &mut self.row else { return Vec::new() };
        let invert = |row: &mut Row, area| {
            if let Some(screen) = &mut row.screen {
                screen.canvas.invert(area);
                let _ = row.window.show(&screen.canvas, area);
            }
        };
        let plain = |action: &Action| !matches!(action, Action::Volume(_));
        match event {
            x11::Event::Redraw => (row.asked, row.screen) = (true, None),
            x11::Event::Close => (self.row, self.panel) = (None, None),
            x11::Event::Press(x, y) => {
                let hit = row.screen.as_ref().and_then(|screen| screen.hit(x, y - row.window.down));
                if let Some((area, action)) = hit.map(|hit| (hit.area, hit.action.clone())) {
                    if plain(&action) {
                        invert(row, area);
                    }
                    row.pressed = Some((area, action));
                }
            }
            x11::Event::Release(x, y) => {
                if let Some((area, action)) = row.pressed.take() {
                    if plain(&action) {
                        invert(row, area);
                    }
                    if area.contains(x, y - row.window.down) {
                        return self.app.act(action, now);
                    }
                }
            }
            x11::Event::Resize(..) | x11::Event::Visible(_) => {}
        }
        Vec::new()
    }

    /// Music goes on without the row, so nothing here ends Spindle.
    fn draw_row(&mut self) {
        let wanted = self.panel.filter(|_| self.app.has_row());
        if self.row.as_ref().map(|row| row.panel) != wanted {
            self.row = None;
            let height = wanted.and_then(|panel| ui::row_height(panel.area.w, panel.room));
            if let (Some(panel), Some(height)) = (wanted, height) {
                match self.open_row(panel, height) {
                    Ok(row) => self.row = Some(row),
                    Err(error) => {
                        note(&format!("no controls below the panel: {error}"));
                        self.panel = None;
                    }
                }
            }
        }
        let Some(row) = self.row.as_mut().filter(|row| row.asked && row.pressed.is_none()) else {
            return;
        };
        let (width, height) = (row.window.width, row.window.height - row.window.down);
        let next = ui::row(&self.app.model, &mut self.fonts, width, height);
        let areas = match &row.screen {
            Some(before) => next.canvas.changes(&before.canvas),
            None => vec![draw::rect(0, 0, width, height)],
        };
        for area in areas {
            let _ = row.window.show(&next.canvas, area);
        }
        row.screen = Some(next);
    }

    fn open_row(&mut self, panel: Panel, height: i32) -> io::Result<Row> {
        let down = panel.area.h;
        let area = draw::rect(panel.area.x, panel.area.y, panel.area.w, down + height);
        let (window, mut input) = x11::open_over(panel::TITLE, area, panel.window, down)?;
        self.rows += 1;
        let (row, events) = (self.rows, self.shared.events.clone());
        thread::Builder::new().name("row".into()).spawn(move || {
            while let Ok(event) = input.next() {
                if events.send(Message::Row(row, event)).is_err() {
                    return;
                }
            }
            let _ = events.send(Message::Row(row, x11::Event::Close));
        })?;
        Ok(Row { window, panel, asked: false, screen: None, pressed: None })
    }

    fn draw(&mut self) -> io::Result<()> {
        if !self.app.visible || self.pressed.is_some() {
            return Ok(());
        }
        let (width, height) = (self.window.width, self.window.height);
        let next = ui::draw(&self.app.model, &mut self.fonts, width, height, Instant::now());
        let artwork = match &self.app.model.view {
            View::Playing => self.app.model.player.artwork.as_ref().map(|art| art.pixels.as_ptr()),
            _ => None,
        };
        let artwork = artwork.map(|pixels| pixels as usize);
        let whole = draw::rect(0, 0, width, height);
        let areas = match &self.screen {
            // A black frame first clears the traces e-ink keeps of the previous picture.
            Some(_) if artwork.is_some() && artwork != self.artwork => {
                let mut black = Canvas::new(width, height);
                black.fill(whole, BLACK);
                self.window.show(&black, whole)?;
                thread::sleep(FLASH);
                vec![whole]
            }
            Some(before) => next.canvas.changes(&before.canvas),
            None => vec![whole],
        };
        for area in areas {
            self.window.show(&next.canvas, area)?;
        }
        if artwork.is_some() {
            self.artwork = artwork;
        }
        self.screen = Some(next);
        Ok(())
    }

    /// Music that starts is checked at once, or an empty battery would play on until next time.
    fn battery_due(&self) -> bool {
        let started = self.app.playing_since;
        self.checked.is_none_or(|at| at.elapsed() >= self.battery_every || started > Some(at))
    }

    fn check_device(&mut self) {
        let battery = self.battery_due();
        if battery {
            self.checked = Some(Instant::now());
        }
        let shared = self.shared.clone();
        self.device.run(move || {
            shared.send(Event::Online(kindle::online()));
            if !shared.pairing.load(SeqCst) {
                shared.changes.lock().unwrap().close_doors();
            }
            if battery && let Some((level, charging)) = kindle::battery() {
                shared.send(Event::Battery { level, charging });
            }
        });
    }

    /// Returns false when it is time to stop.
    #[must_use]
    fn perform(&mut self, effects: Vec<Effect>) -> bool {
        for effect in effects {
            let shared = self.shared.clone();
            let send = |command: fn(&Engine) -> bool| {
                if !shared.engine().is_some_and(|engine| command(&engine)) {
                    note("the player did not take a command");
                }
            };
            match effect {
                Effect::Quit => return false,
                Effect::Resume => send(Engine::resume),
                Effect::Pause => send(Engine::pause),
                Effect::Next => send(Engine::next),
                Effect::Previous => send(Engine::previous),
                Effect::Activate => send(Engine::activate),
                Effect::Seek(to) => {
                    shared.engine().map(|engine| engine.seek(to));
                }
                Effect::Volume(percent) => {
                    shared.engine().map(|engine| engine.volume(percent));
                }
                Effect::Shuffle(on) => {
                    shared.engine().map(|engine| engine.shuffle(on));
                }
                Effect::Hide => {
                    let _ = self.window.hide();
                    self.askers.clear();
                }
                Effect::ComeForward => {
                    let _ = self.window.raise();
                }
                Effect::StayAwake => self.device.run(kindle::stay_awake),
                Effect::Listen => {
                    shared.ask_port(Ask::Look);
                    self.device.run(move || listen(&shared));
                }
                Effect::Rest => shared.ask_port(Ask::Rest),
                Effect::Release => {
                    // A computer waits for this, so it does not queue behind the library.
                    shared.player.fetch_add(1, SeqCst);
                    thread::spawn(move || {
                        // Stays locked until the player has ended, so no second one starts.
                        let mut slot = shared.engine.lock().unwrap();
                        if let Some(engine) = slot.take() {
                            engine.stop();
                        }
                    });
                }
                Effect::Pairing(open) => self.device.run(move || doors(&shared, open)),
                Effect::Play { collection, track } => {
                    self.library.run(move || play(&shared, &collection, track.as_deref()));
                }
                Effect::LoadShelf(shelf) => self.library.run(move || {
                    let found = shared.with_spotify(|spotify| spotify.shelf(shelf));
                    shared.send(Event::Shelf(shelf, found));
                }),
                Effect::LoadTracks(collection) => self.library.run(move || {
                    let found = shared.with_spotify(|spotify| spotify.tracks(&collection));
                    shared.send(Event::Tracks(collection.uri, found));
                }),
                Effect::FindActiveDevice => self.library.run(move || {
                    if let Ok(name) = shared.with_spotify(Spotify::active_device) {
                        shared.send(Event::ActiveDevice(name));
                    }
                }),
                Effect::LoadArtwork(url) => {
                    let side = ui::artwork_side(self.window.width, self.window.height);
                    self.pictures.run(move || {
                        let picture = picture(&url).map(|image| draw::artwork(&image, side));
                        shared.send(Event::Artwork(url, picture));
                    });
                }
                Effect::SetUp => self.library.run(move || set_up(&shared, false)),
                Effect::Update => self.library.run(move || set_up(&shared, true)),
                Effect::SignIn => self.library.run(move || {
                    let offered =
                        shared.spotify.lock().unwrap().as_ref().map(Spotify::offer_sign_in);
                    let ready = matches!(offered, Some(Ok(())));
                    if !ready {
                        note("the sign-in file could not be written");
                    }
                    shared.send(Event::SignInReady(ready));
                }),
                Effect::LookForUpdate => {
                    thread::spawn(move || {
                        let found = shared.places.update().look();
                        shared.send(Event::Update(found.map_err(|error| no_update(&error))));
                    });
                }
                Effect::InstallUpdate(offer) => {
                    thread::spawn(move || {
                        let free = || !shared.computer.load(SeqCst);
                        let done = shared.places.update().fetch(&offer, free);
                        shared.send(Event::Updated(done.map_err(|error| match free() {
                            true => no_update(&error),
                            false => {
                                "Your Kindle is connected to a computer. Eject it first.".into()
                            }
                        })));
                    });
                }
                Effect::Reopen => {
                    note("ends for an update");
                    // Only one of them may install it, once all of this has ended.
                    self.askers.retain(control::waits);
                    if let Some(asker) = self.askers.last_mut() {
                        control::tell_updated(asker);
                    }
                    return false;
                }
                Effect::SaveReport => self.device.run(move || {
                    let places = &shared.places;
                    let saved = report::save(&places.drive, &places.paths).is_ok();
                    shared.send(Event::ReportSaved(saved));
                }),
            }
        }
        true
    }
}

/// `Sleeping` is not here, because the Kindle may be kept awake.
fn about_port(event: kindle::Event) -> Option<Ask> {
    match event {
        kindle::Event::Output(kindle::Output::Bluetooth) => Some(Ask::Taken),
        kindle::Event::Computer(true) => Some(Ask::Rest),
        kindle::Event::Output(kindle::Output::Nothing) | kindle::Event::NotCharging => {
            Some(Ask::Free)
        }
        kindle::Event::Computer(false) | kindle::Event::Awake => Some(Ask::Look),
        kindle::Event::Output(kindle::Output::Usb) | kindle::Event::Sleeping => None,
    }
}

fn watch_port(shared: &Shared, asks: &Receiver<Ask>) {
    let port = Port {
        switch: shared.places.drive.join(port::SWITCH),
        add_on: shared.places.folder.path(port::ADD_ON_FILE),
        changes: &shared.changes,
        tell: &|trouble| {
            shared.send(match trouble {
                Some(trouble) => Event::Headphones(trouble),
                None => {
                    if port::card().is_some() {
                        listen_to_buttons(shared.events.clone());
                    }
                    let output = kindle::output().unwrap_or(kindle::Output::Nothing);
                    if output == kindle::Output::Bluetooth {
                        shared.ask_port(Ask::Taken);
                    }
                    Event::Kindle(kindle::Event::Output(output))
                }
            });
        },
    };
    port.watch(asks);
}

fn listen_to_buttons(events: Sender<Message>) {
    let press = move |button| {
        let _ = events.send(Message::App(Event::Button(button)));
    };
    let _ = thread::Builder::new().name("buttons".into()).spawn(|| buttons::watch(press));
}

fn listen(shared: &Shared) {
    if let Err(error) = shared.changes.lock().unwrap().switch_bluetooth_on() {
        note(&format!("could not switch Bluetooth on: {error}"));
    }
}

fn doors(shared: &Shared, open: bool) {
    shared.pairing.store(open, SeqCst);
    if !open {
        for attempt in 0..3 {
            thread::sleep(Duration::from_secs(attempt));
            if shared.changes.lock().unwrap().close_doors() {
                return;
            }
        }
        note("a pairing port could not be closed yet");
        return;
    }
    // The player may say that it is waiting just before it listens.
    let port = (0..10).find_map(|attempt| {
        thread::sleep(Duration::from_millis(if attempt == 0 { 0 } else { 200 }));
        shared.engine()?.process().and_then(kindle::public_port)
    });
    let Some(port) = port else {
        note("the player has no pairing port");
        return;
    };
    for _ in 0..3 {
        match shared.changes.lock().unwrap().open_doors(port) {
            Ok(()) => return,
            Err(error) => note(&format!("pairing: {error}")),
        }
        thread::sleep(Duration::from_secs(1));
    }
}

fn play(shared: &Shared, collection: &str, track: Option<&str>) {
    let Some(engine) = shared.engine() else { return };
    let Some(track) = track else {
        engine.play(collection);
        return;
    };
    let started = shared.with_spotify(|spotify| spotify.play(DEVICE_NAME, collection, track));
    if let Ok(false) = started {
        engine.play(track);
    }
    shared.send(Event::Started(started.map(|_| ())));
}

/// Pictures come only from Spotify's own servers.
fn picture(url: &str) -> Option<jpeg::Image> {
    let host = url.strip_prefix("https://")?.split('/').next()?;
    if !["scdn.co", "spotifycdn.com"].iter().any(|own| {
        host.strip_suffix(own).is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    }) {
        return None;
    }
    let reply = http::send(&Request { method: Method::Get, url, token: None, body: None }).ok()?;
    jpeg::decode(&reply.body).filter(|_| reply.status == 200)
}

/// Does whatever is still missing and starts the engine. Safe to run again at any time.
fn set_up(shared: &Arc<Shared>, update: bool) {
    let player = shared.player.fetch_add(1, SeqCst) + 1;
    let next = start(shared, player, update);
    if shared.player.load(SeqCst) == player {
        shared.send(Event::Setup(next));
    }
}

fn start(shared: &Arc<Shared>, player: u32, update: bool) -> Setup {
    if let Some(engine) = shared.engine.lock().unwrap().take() {
        engine.stop();
    }
    let next = prepare(shared, update).unwrap_or_else(|error| {
        note(&format!("setup: {:?}", error.kind()));
        Some(Setup::Failed(explain(&error)))
    });
    if let Some(next) = next {
        if next == Setup::Unreachable {
            once_reachable(shared, player, move |shared| {
                shared.send(Event::Reachable { update });
                true
            });
        }
        return next;
    }
    let (events, received) = channel();
    {
        // Checked under the lock, so nothing starts once `Release` has looked for it.
        let mut slot = shared.engine.lock().unwrap();
        if shared.player.load(SeqCst) != player {
            return Setup::Starting;
        }
        match Engine::start(shared.places.paths.clone(), events) {
            Ok(engine) => *slot = Some(engine),
            Err(error) => return Setup::Failed(explain(&error)),
        }
    }
    let forward = shared.clone();
    thread::spawn(move || {
        for event in received {
            match &event {
                engine::Event::Account { paired, active } => {
                    note(&format!("player ready, paired {paired}, active {active}"));
                }
                engine::Event::Playback(playback) => note(&format!("{playback:?}")),
                engine::Event::Expired | engine::Event::Broken | engine::Event::Unreachable => {
                    note(&format!("{event:?}"))
                }
                _ => {}
            }
            let _ = forward.events.send(Message::Engine(player, event));
        }
    });
    let finish = |shared: &Shared| {
        shared.spotify.lock().unwrap().as_mut().is_none_or(Spotify::finish_sign_in)
    };
    // The player may be ready before Spotify has answered, so this must not hold up "Starting".
    let waiting = shared.clone();
    thread::spawn(move || {
        if !finish(&waiting) {
            once_reachable(&waiting, player, move |shared| {
                let finished = finish(shared);
                if finished {
                    shared.send(Event::SignedIn);
                }
                finished
            });
        }
    });
    Setup::Starting
}

/// Tries something until it works, unless the player it is for has been replaced.
fn once_reachable(
    shared: &Arc<Shared>,
    player: u32,
    job: impl Fn(&Shared) -> bool + Send + 'static,
) {
    let shared = shared.clone();
    thread::spawn(move || {
        loop {
            thread::sleep(NEXT_TRY);
            let reachable = http::reachable();
            if shared.player.load(SeqCst) != player || (reachable && job(&shared)) {
                return;
            }
        }
    });
}

fn no_update(error: &io::Error) -> String {
    note(&format!("update: {:?}, {error}", error.kind()));
    match error.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::PermissionDenied => explain(error),
        io::ErrorKind::Other if error.get_ref().is_some() => error.to_string(),
        _ if !http::reachable() => "Check that your Kindle is connected to Wi-Fi.".into(),
        _ => "GitHub didn’t send the update. Try again later.".into(),
    }
}

/// Our own errors are written for the owner. The system's are not.
fn explain(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::StorageFull => "Your Kindle is full. Free some space first.".into(),
        io::ErrorKind::Other if error.get_ref().is_some() => error.to_string(),
        _ => "A file could not be read or saved on your Kindle.".into(),
    }
}

fn prepare(shared: &Shared, update: bool) -> io::Result<Option<Setup>> {
    let Places { paths, folder, drive } = &shared.places;
    let file = drive.join("setup.txt");
    let setup = settings::read_setup(&file);
    install::tidy(paths);
    shared.places.update().tidy();
    // Left if the cable came out while the installer was writing.
    let _ = settings::erase(&drive.join("setup.txt.new"));
    let mut account = folder.account().unwrap_or_default();
    if let Some(client) = &setup.client
        && *client != account.client
    {
        account = Account { client: client.clone(), refresh: None };
        folder.save(&account)?;
    }
    if let Err(error) = oauth::adopt(folder, drive, &mut account) {
        note(&format!("the installer's sign-in could not be moved: {error}"));
    }
    let stored = folder.path("key-stored");
    if account.client.is_empty() || (setup.key.is_none() && !stored.exists()) {
        return Ok(Some(Setup::Keys));
    }
    let mut spotify = Spotify::new(folder.clone(), drive.clone(), account);
    if update || paths.version().is_none() {
        if !http::reachable() {
            return Ok(Some(Setup::Unreachable));
        }
        // The code may be too old by the time the player is there.
        spotify.finish_sign_in();
        shared.send(Event::Setup(Setup::Download));
        if let Err(error) = install::fetch(paths) {
            return if http::reachable() { Err(error) } else { Ok(Some(Setup::Unreachable)) };
        }
        note("player downloaded");
    }
    if let Some(key) = &setup.key {
        std::fs::create_dir_all(&paths.data)?;
        if !paths.store_key(key)? {
            return Err(io::Error::other(
                "Spotify’s player didn’t accept the key in setup.txt. Copy it again.",
            ));
        }
        std::fs::write(&stored, "")?;
        settings::erase(&file)?;
    }
    *shared.spotify.lock().unwrap() = Some(spotify);
    Ok(None)
}

/// Turns a request to end into a message, so everything is put back first.
///
/// This uses a handler because programs Spindle starts would inherit blocked signals, and the
/// engine would then ignore being told to stop.
fn stop_on_signals(events: Sender<Message>) -> io::Result<()> {
    static WAKE: AtomicI32 = AtomicI32::new(-1);
    unsafe extern "C" {
        fn signal(number: i32, handler: extern "C" fn(i32)) -> usize;
        fn write(file: i32, data: *const c_void, length: usize) -> isize;
    }
    extern "C" fn wake(_: i32) {
        // SAFETY: write is async-signal-safe and the byte is static.
        unsafe { write(WAKE.load(Relaxed), b"x".as_ptr().cast(), 1) };
    }
    const HANGUP: i32 = 1;
    const INTERRUPT: i32 = 2;
    const TERMINATE: i32 = 15;
    let (mut woken, waker) = UnixStream::pair()?;
    WAKE.store(waker.into_raw_fd(), Relaxed);
    for number in [HANGUP, INTERRUPT, TERMINATE] {
        // SAFETY: the handler only does what a signal handler may do.
        unsafe { signal(number, wake) };
    }
    thread::Builder::new().name("signals".into()).spawn(move || {
        let _ = woken.read(&mut [0]);
        let _ = events.send(Message::Stop);
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_errors_are_never_shown_as_they_are() {
        for kind in [io::ErrorKind::StorageFull, io::ErrorKind::PermissionDenied] {
            assert!(explain(&io::Error::new(kind, "raw text")).contains("Kindle"));
        }
        assert!(!explain(&io::Error::from_raw_os_error(5)).contains("os error"));
        assert_eq!(explain(&io::Error::other("Ours.")), "Ours.");
    }

    #[test]
    fn a_computer_gets_the_port() {
        assert!(matches!(about_port(kindle::Event::Computer(true)), Some(Ask::Rest)));
        assert!(matches!(about_port(kindle::Event::Computer(false)), Some(Ask::Look)));
    }

    #[test]
    fn pictures_from_other_servers_are_refused() {
        for url in ["https://evil.example/a", "https://notscdn.co/a", "http://i.scdn.co/a"] {
            assert!(picture(url).is_none());
        }
    }
}
