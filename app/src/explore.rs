//! Walks through everything `App` can do, for `models/check.py` to compare with the TLA+ models.

use super::*;
use std::collections::HashSet;

const PERIOD: Duration = Duration::from_secs(300);

fn name(effect: &Effect) -> &'static str {
    match effect {
        Effect::Resume => "resume",
        Effect::Pause => "pause",
        Effect::Activate => "activate",
        Effect::Play { .. } => "play",
        Effect::FindActiveDevice => "find active device",
        Effect::StayAwake => "stay awake",
        Effect::Rest => "rest",
        Effect::Listen => "listen",
        Effect::ComeForward => "come forward",
        Effect::Hide => "hide",
        Effect::Quit => "quit",
        Effect::Release => "release",
        Effect::Pairing(true) => "open ports",
        Effect::Pairing(false) => "close ports",
        Effect::SetUp => "set up",
        Effect::Update => "update",
        Effect::SignIn => "sign in",
        Effect::SaveReport => "save report",
        Effect::LoadShelf(_) => "load",
        _ => "other",
    }
}

type Step = (&'static str, fn(&mut App, &mut Instant) -> Option<Vec<Effect>>);

/// Prints every step from every state that can be reached.
fn walk(start: App, steps: &[Step], describe: fn(&App, Instant) -> String) {
    let now = Instant::now();
    let mut seen = HashSet::from([describe(&start, now)]);
    let mut left = vec![(start, now)];
    while let Some((before, then)) = left.pop() {
        for (event, step) in steps {
            let (mut app, mut now) = (before.clone(), then);
            let Some(effects) = step(&mut app, &mut now) else { continue };
            let mut names: Vec<_> = effects.iter().map(name).collect();
            names.sort_unstable();
            let after = describe(&app, now);
            println!("step {}|{event}|{}|{after}", describe(&before, then), names.join(","));
            if !names.contains(&"quit") && seen.insert(after) {
                left.push((app, now));
            }
        }
    }
}

fn event(app: &mut App, now: Instant, event: Event) -> Option<Vec<Effect>> {
    Some(app.handle(event, now))
}

fn sound(app: &mut App, now: Instant, output: Output) -> Option<Vec<Effect>> {
    event(app, now, Event::Kindle(kindle::Event::Output(output)))
}

fn player(app: &mut App, now: Instant, said: engine::Event) -> Option<Vec<Effect>> {
    event(app, now, Event::Engine(said))
}

fn tap(app: &mut App, now: Instant, action: Action) -> Option<Vec<Effect>> {
    (!app.hidden).then(|| app.act(action, now))
}

const PLAYBACK: &[Step] = &[
    ("nothing", |app, now| sound(app, *now, Output::Nothing)),
    ("bluetooth", |app, now| sound(app, *now, Output::Bluetooth)),
    ("usb", |app, now| sound(app, *now, Output::Usb)),
    ("playing", |app, now| player(app, *now, engine::Event::Playback(Playback::Playing))),
    ("loading", |app, now| player(app, *now, engine::Event::Playback(Playback::Loading))),
    ("paused", |app, now| player(app, *now, engine::Event::Playback(Playback::Paused))),
    ("stopped", |app, now| player(app, *now, engine::Event::Playback(Playback::Stopped))),
    ("active", |app, now| player(app, *now, engine::Event::Active(true))),
    ("inactive", |app, now| player(app, *now, engine::Event::Active(false))),
    ("refused", |app, now| player(app, *now, engine::Event::Refused(String::new()))),
    ("no sound", |app, now| event(app, *now, Event::NoSound)),
    ("battery empty", |app, now| event(app, *now, Event::Battery { level: 5, charging: false })),
    ("ready to sleep", |app, now| event(app, *now, Event::Kindle(kindle::Event::Sleeping))),
    ("tap play", |app, now| tap(app, *now, Action::PlayPause)),
    ("tap song", |app, now| {
        tap(app, *now, Action::Play { collection: Collection::default(), track: None })
    }),
    ("tap play here", |app, now| {
        app.model.player.elsewhere.as_ref()?;
        tap(app, *now, Action::PlayHere)
    }),
    ("tap close", |app, now| tap(app, *now, Action::Quit)),
    ("tap book", |app, _| Some(app.show_again())),
    ("cover", |app, now| {
        app.seen(!app.visible, *now);
        Some(Vec::new())
    }),
    ("wait", |app, now| {
        app.next_tick(*now)?;
        *now += PERIOD;
        app.heard = Some(*now);
        Some(app.tick(*now))
    }),
];

fn playback(app: &App, now: Instant) -> String {
    let output = app.output.map_or("unknown".into(), |output| format!("{output:?}").to_lowercase());
    let age = |at: Instant| (now - at).as_secs() / PERIOD.as_secs();
    let quiet = app.quiet_since.map_or("no".into(), |at| age(at).min(2).to_string());
    let asked = app.taking_over.is_some_and(|at| now - at < TAKEOVER_LIMIT);
    format!(
        "active={} asked={asked} elsewhere={} hidden={} output={output} playback={} quiet={quiet} \
         seen={} there={}",
        app.active,
        app.model.player.elsewhere.is_some(),
        app.hidden,
        format!("{:?}", app.model.player.playback).to_lowercase(),
        app.visible,
        app.playing_there,
    )
}

#[test]
#[ignore = "prints a graph for models/check.py"]
fn explore_playback() {
    let mut app = App::new();
    let now = Instant::now();
    app.handle(Event::Engine(engine::Event::Account { paired: true, active: false }), now);
    app.handle(Event::Engine(engine::Event::Track(Some(Track::default()))), now);
    walk(app, PLAYBACK, playback);
}

fn message(app: &App) -> &'static str {
    let View::Notice(notice) = &app.model.view else {
        return if app.model.view == View::Playing { "playing" } else { "library" };
    };
    match notice.title.as_str() {
        "Finish setup on your computer" => "keys",
        "Getting Spotify’s player" => "download",
        "Setup didn’t finish" => "failed",
        "Spotify’s player needs an update" => "outdated",
        "Starting" => "starting",
        "Waiting for Spotify" => "unreachable",
        "Choose Spindle in Spotify" => "pairing",
        "Sign in to see your library" => "signin",
        "Sign-in didn’t finish" => "sign-in refused",
        "The sign-in file couldn’t be saved" => "no sign-in file",
        "Spotify’s player keeps stopping" => "broken",
        "Connected to a computer" => "computer",
        "Report saved" => "report saved",
        "The report couldn’t be saved" => "report failed",
        other => panic!("a message the model does not know: {other}"),
    }
}

/// Taps the button of the message on screen, if it does this.
fn button(app: &mut App, now: Instant, wanted: Action) -> Option<Vec<Effect>> {
    let View::Notice(Notice { button: Some((_, action)), .. }) = &app.model.view else {
        return None;
    };
    (**action == wanted).then(|| app.act(wanted, now))
}

const SETUP: &[Step] = &[
    ("keys", |app, now| event(app, *now, Event::Setup(Setup::Keys))),
    ("download", |app, now| event(app, *now, Event::Setup(Setup::Download))),
    ("failed", |app, now| event(app, *now, Event::Setup(Setup::Failed("no space".into())))),
    ("starting", |app, now| event(app, *now, Event::Setup(Setup::Starting))),
    ("unpaired", |app, now| {
        player(app, *now, engine::Event::Account { paired: false, active: false })
    }),
    ("paired", |app, now| {
        let active = app.active;
        player(app, *now, engine::Event::Account { paired: true, active })
    }),
    ("expired", |app, now| player(app, *now, engine::Event::Expired)),
    ("unreachable", |app, now| player(app, *now, engine::Event::Unreachable)),
    ("waits for spotify", |app, now| event(app, *now, Event::Setup(Setup::Unreachable))),
    ("spotify is back", |app, now| event(app, *now, Event::Reachable { update: false })),
    ("back for the update", |app, now| event(app, *now, Event::Reachable { update: true })),
    ("broken", |app, now| player(app, *now, engine::Event::Broken)),
    ("sign-in expired", |app, now| {
        event(app, *now, Event::Shelf(Shelf::Playlists, Err(Failure::Expired)))
    }),
    ("sign-in refused", |app, now| {
        event(app, *now, Event::Shelf(Shelf::Playlists, Err(Failure::Refused)))
    }),
    ("sign-in file saved", |app, now| event(app, *now, Event::SignInReady(true))),
    ("no sign-in file", |app, now| event(app, *now, Event::SignInReady(false))),
    ("music starts", |app, now| {
        player(app, *now, engine::Event::Track(Some(Track::default())));
        player(app, *now, engine::Event::Active(true));
        player(app, *now, engine::Event::Playback(Playback::Playing))
    }),
    ("next song", |app, now| {
        app.sounding().then(|| player(app, *now, engine::Event::Playback(Playback::Playing)))?
    }),
    ("music stops", |app, now| {
        app.sounding().then(|| player(app, *now, engine::Event::Playback(Playback::Paused)))?
    }),
    ("tap music", |app, now| {
        let shown = app.model.signed_out && app.model.view != View::Playing;
        (shown && app.model.player.track.is_some())
            .then(|| app.act(Action::Show(View::Playing), *now))
    }),
    ("tap library", |app, now| {
        let library = View::Library { shelf: Shelf::Playlists, page: 0 };
        (app.model.view == View::Playing).then(|| app.act(Action::Show(library), *now))
    }),
    ("computer connected", |app, now| {
        event(app, *now, Event::Kindle(kindle::Event::Computer(true)))
    }),
    ("computer gone", |app, now| event(app, *now, Event::Kindle(kindle::Event::Computer(false)))),
    ("nobody chooses it", |app, now| {
        *now = app.pairing_since? + app.quiet_limit;
        Some(app.tick(*now))
    }),
    ("tap retry", |app, now| button(app, *now, Action::Retry)),
    ("tap sign in", |app, now| button(app, *now, Action::SignIn)),
    ("tap report", |app, now| button(app, *now, Action::SaveReport)),
    ("report saved", |app, now| event(app, *now, Event::ReportSaved(true))),
    ("report failed", |app, now| event(app, *now, Event::ReportSaved(false))),
];

fn setup(app: &App, _: Instant) -> String {
    let stage = match &app.setup {
        Setup::Failed(_) => "failed".into(),
        stage => format!("{stage:?}").to_lowercase(),
    };
    format!(
        "ports={} screen={} song={} sounds={} stage={stage}",
        app.setup == Setup::Pairing,
        message(app),
        app.model.player.track.is_some(),
        app.sounding(),
    )
}

#[test]
#[ignore = "prints a graph for models/check.py"]
fn explore_setup() {
    walk(App::new(), SETUP, setup);
}
