mod app;
mod audio;
mod buttons;
mod child;
mod control;
mod draw;
mod engine;
mod font;
mod http;
mod install;
mod jpeg;
mod json;
mod kindle;
mod measure;
mod model;
mod oauth;
mod panel;
mod port;
mod raster;
mod report;
mod run;
mod settings;
mod spotify;
mod ui;
mod update;
mod ws;
mod x11;

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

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

fn restore(folder: &settings::Folder) -> std::io::Result<()> {
    let mut changes = run::changes(folder);
    let turning =
        !changes.left(|change| change == kindle::Change::Host).is_empty() && !port::left_turned();
    let mut done = changes.undo(|_| true);
    if turning && port::turns_late() {
        done &= run::changes(folder).undo(|_| true);
    }
    match done {
        true => Ok(()),
        false => Err(std::io::Error::other("something could not be put back")),
    }
}

/// Runs the player and tidies up after it, however it ends.
fn guard(folder: &settings::Folder) -> std::io::Result<()> {
    let _lock = control::lock(&folder.path("lock"))?;
    let status = Command::new(std::env::current_exe()?).arg("run").status()?;
    if !status.success() {
        report::start(folder.path("log.txt"))?;
        report::note(&format!("the player ended early: {status}"));
    }
    restore(folder)
}

fn main() -> ExitCode {
    let task = std::env::args().nth(1);
    if task.as_deref() == Some("measure") {
        let picture = std::env::args_os().nth(2);
        return finish(measure::run(picture.as_deref().map(Path::new)));
    }
    let result = places().and_then(|places| {
        let control = places.folder.path("control.socket");
        match task.as_deref() {
            None | Some("open") => match control::open(&control, &places.folder.path("lock"))? {
                control::End::Closed => Ok(()),
                control::End::Updated => {
                    let error = Command::new("sh").arg(places.update().book()).exec();
                    Err(error)
                }
            },
            Some("stop") => control::stop(&control),
            Some("guard") => guard(&places.folder),
            Some("run") => {
                report::start(places.folder.path("log.txt"))?;
                report::note("started");
                run::run(places)
            }
            Some("restore") => restore(&places.folder),
            Some("report") => {
                report::start(places.folder.path("log.txt"))?;
                report::save(&places.drive, &places.paths)
            }
            Some("tone") => audio::tone(&audio::Output::Kindle),
            Some("version") => {
                println!("{}", env!("CARGO_PKG_VERSION"));
                Ok(())
            }
            Some(_) => {
                Err(std::io::Error::other("usage: spindle [open|stop|restore|report|tone|version]"))
            }
        }
    });
    finish(result)
}

fn finish(result: std::io::Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report::note(&format!("ended: {error}"));
            eprintln!("spindle: {error}");
            ExitCode::FAILURE
        }
    }
}
