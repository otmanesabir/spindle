//! Times the work Spindle does on this device. Shows nothing and changes nothing.

use crate::app::App;
use crate::draw::{Fonts, artwork};
use crate::jpeg::{self, Image};
use crate::model::*;
use crate::ui;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

const SIZE: (i32, i32) = (1236, 1648);
const ROUNDS: usize = 9;

fn milliseconds(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

/// The middle of several runs, so one interruption does not count.
fn time<T>(what: &str, mut work: impl FnMut() -> T) -> T {
    let mut last = None;
    let mut times: Vec<Duration> = (0..ROUNDS)
        .map(|_| {
            let start = Instant::now();
            last = Some(work());
            start.elapsed()
        })
        .collect();
    times.sort();
    println!("{what}: {:.1} ms", milliseconds(times[ROUNDS / 2]));
    last.unwrap()
}

fn sample(view: View, picture: Rc<Image>) -> Model {
    let track = |number: usize| Track {
        uri: format!("spotify:track:{number}"),
        title: format!("A song title of usual length {number}"),
        artist: "The name of the artist".into(),
        length: Duration::from_secs(200 + number as u64),
        artwork: None,
    };
    let collection = |number: usize| Collection {
        uri: format!("spotify:playlist:{number}"),
        title: format!("A playlist {number}"),
        detail: format!("{number} songs"),
    };
    let mut model = App::new().model;
    model.view = view;
    model.player = Player {
        playback: Playback::Playing,
        track: Some(track(1)),
        position: Some(Position { at: Duration::from_secs(63), when: Instant::now() }),
        volume: 30,
        artwork: Some(picture),
        ..Player::default()
    };
    model.shelf = Load::Ready((0..50).map(collection).collect());
    model.tracks = Load::Ready((0..50).map(track).collect());
    model.battery = Some(64);
    model
}

pub fn run(picture: Option<&Path>) -> std::io::Result<()> {
    let side = ui::artwork_side(SIZE.0, SIZE.1);
    let image = match picture {
        Some(path) => {
            let file = std::fs::read(path)?;
            time("read a cover", || jpeg::decode(&file))
                .ok_or_else(|| std::io::Error::other("not a picture"))?
        }
        None => Image { width: 640, height: 640, pixels: vec![128; 640 * 640] },
    };
    let cover = Rc::new(time("fit a cover to the screen", || artwork(&image, side)));

    let collection =
        Collection { uri: String::new(), title: "A playlist".into(), detail: "50 songs".into() };
    let views = [
        ("now playing", View::Playing),
        ("library", View::Library { shelf: Shelf::Playlists, page: 0 }),
        ("songs", View::Tracks { collection, page: 0 }),
    ];
    let start = Instant::now();
    let mut fonts = Fonts::new();
    println!("open the fonts: {:.1} ms", milliseconds(start.elapsed()));
    let mut before = None;
    for (name, view) in views {
        let model = sample(view, cover.clone());
        let start = Instant::now();
        ui::draw(&model, &mut fonts, SIZE.0, SIZE.1, start);
        println!("draw {name}, first time: {:.1} ms", milliseconds(start.elapsed()));
        let screen = time(&format!("draw {name}"), || {
            ui::draw(&model, &mut fonts, SIZE.0, SIZE.1, Instant::now())
        });
        if let Some(before) = before.replace(screen.canvas.clone()) {
            time(&format!("find what changed for {name}"), || screen.canvas.changes(&before));
        }
    }
    Ok(())
}
