mod app;
mod audio;
mod draw;
mod engine;
mod font;
mod http;
mod install;
mod jpeg;
mod json;
mod kindle;
mod model;
mod oauth;
mod raster;
mod report;
mod run;
mod settings;
mod spotify;
mod ui;
mod ws;
mod x11;

use std::path::PathBuf;
use std::process::ExitCode;

fn place(name: &str, usual: &str) -> PathBuf {
    std::env::var_os(name).map_or_else(|| usual.into(), PathBuf::from)
}

fn places() -> std::io::Result<run::Places> {
    let home = place("SPINDLE_HOME", "/var/local/spindle");
    let drive = place("SPINDLE_DRIVE", "/mnt/us/spindle");
    let paths = engine::Paths {
        program: place("SPINDLE_PROGRAM", "/var/local/spindle/player"),
        data: home.join("soloist"),
        cache: drive.join("cache"),
        socket: home.join("audio.socket"),
    };
    Ok(run::Places { paths, folder: settings::Folder::open(home)?, drive })
}

fn main() -> ExitCode {
    let task = std::env::args().nth(1);
    let result = places().and_then(|places| match task.as_deref() {
        None => {
            report::start(places.folder.path("log.txt"))?;
            report::note("started");
            run::run(places)
        }
        Some("restore") => match run::changes(&places.folder).undo(|_| true) {
            true => Ok(()),
            false => Err(std::io::Error::other("something could not be put back")),
        },
        Some("report") => {
            report::start(places.folder.path("log.txt"))?;
            report::save(&places.drive, &places.paths)
        }
        Some("version") => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some(_) => Err(std::io::Error::other("usage: spindle [restore|report|version]")),
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report::note(&format!("ended: {error}"));
            eprintln!("spindle: {error}");
            ExitCode::FAILURE
        }
    }
}
