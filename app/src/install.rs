//! Fetches Soloist from Spotify. It may not be passed on, so every Kindle gets its own copy.

use crate::child;
use crate::engine::Paths;
use crate::http;
use crate::kindle::end_with_us;
use crate::report::note;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const URL: &str = "https://soloist-builds.spotifycdn.com/soloist_release_arm32.tar.gz";
const MAX_ARCHIVE: u64 = 64 << 20;
const UNPACK_LIMIT: Duration = Duration::from_secs(300);

fn find(folder: &Path) -> Option<PathBuf> {
    let direct = folder.join("soloist");
    if direct.is_file() {
        return Some(direct);
    }
    let folders = fs::read_dir(folder).ok()?.flatten();
    folders.map(|entry| entry.path().join("soloist")).find(|path| path.is_file())
}

/// Removes what a download that was cut short has left behind.
pub fn tidy(paths: &Paths) {
    let _ = fs::remove_dir_all(paths.program.join("download"));
}

/// Downloads a new copy, checks that it runs, and only then replaces the old one.
pub fn fetch(paths: &Paths) -> io::Result<()> {
    let url = std::env::var("SPINDLE_SOLOIST_URL").unwrap_or(URL.into());
    let folder = paths.program.join("download");
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder)?;
    let result = replace(paths, &url, &folder);
    let _ = fs::remove_dir_all(&folder);
    result
}

fn replace(paths: &Paths, url: &str, folder: &Path) -> io::Result<()> {
    let archive = folder.join("soloist.tar.gz");
    http::download(url, &archive, MAX_ARCHIVE, |_| false).map_err(|error| {
        note(&format!("download: {:?}", error.kind()));
        match error.kind() {
            io::ErrorKind::StorageFull => error,
            _ => io::Error::other("The download from Spotify didn’t finish."),
        }
    })?;
    unpack(&archive, folder)?;
    fs::remove_file(&archive)?;
    swap(paths, folder)
}

fn swap(paths: &Paths, folder: &Path) -> io::Result<()> {
    let found = find(folder).ok_or_else(|| io::Error::other("The download was incomplete."))?;
    let (new, old) = (paths.program.join("soloist"), folder.join("previous"));
    let replaced = fs::rename(&new, &old).is_ok();
    let result = match fs::rename(found, &new) {
        Ok(()) if paths.version().is_some() => return Ok(()),
        Ok(()) => io::Error::other("The new version doesn’t run on this Kindle."),
        Err(error) => error,
    };
    match replaced {
        true => fs::rename(old, new)?,
        false => _ = fs::remove_file(new),
    }
    Err(result)
}

fn unpack(archive: &Path, folder: &Path) -> io::Result<()> {
    let mut command = Command::new("tar");
    command
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match child::wait(&mut end_with_us(&mut command).spawn()?, UNPACK_LIMIT) {
        Ok(status) if status.success() => Ok(()),
        _ => Err(io::Error::other("The download was damaged, or your Kindle is full.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn program(folder: &Path, code: i32) {
        fs::create_dir_all(folder).unwrap();
        let path = folder.join("soloist");
        fs::write(&path, format!("#!/bin/sh\necho version {code}\nexit {code}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn a_bad_download_never_replaces_a_working_player() {
        let root = std::env::temp_dir().join(format!("spindle-install-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let paths = Paths {
            program: root.join("program"),
            data: root.clone(),
            cache: root.clone(),
            socket: root.clone(),
        };
        program(&paths.program, 0);
        assert_eq!(paths.version().as_deref(), Some("version 0"));
        let folder = paths.program.join("download");
        program(&folder.join("build"), 1);
        assert!(swap(&paths, &folder).is_err());
        assert_eq!(paths.version().as_deref(), Some("version 0"));

        fs::write(paths.program.join("soloist"), "#!/bin/sh\necho old\n").unwrap();
        program(&folder.join("build"), 0);
        swap(&paths, &folder).unwrap();
        assert_eq!(paths.version().as_deref(), Some("version 0"));

        fs::remove_file(paths.program.join("soloist")).unwrap();
        program(&folder.join("build"), 1);
        assert!(swap(&paths, &folder).is_err());
        assert!(!paths.program.join("soloist").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
