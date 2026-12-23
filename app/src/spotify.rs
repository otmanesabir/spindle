//! The parts of Spotify's Web API that Spindle shows: playlists, albums and recent music.

use crate::http::{self, Method, Request, encode};
use crate::json::Json;
use crate::model::{Collection, Shelf, Track};
use crate::oauth::{self, Failure, SignIn, Tokens};
use crate::report::note;
use crate::settings::{Account, Folder};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const API: &str = "https://api.spotify.com/v1";
const MAX_COLLECTIONS: usize = 400;
const MAX_TRACKS: usize = 1000;
const LONGEST_WAIT: u64 = 10;

pub struct Spotify {
    folder: Folder,
    account: Account,
    access: Option<(String, Instant)>,
    /// The account has changed since it was last written down.
    unsaved: bool,
    drive: PathBuf,
    /// What the owner brought back from Spotify's page, until it has been traded for a sign-in.
    answer: Option<(SignIn, String)>,
    /// That was not accepted, and it is not known yet whether an earlier sign-in still works.
    refused: bool,
}

fn unexpected(status: u16, body: &[u8]) -> Failure {
    let reply = Json::parse(&String::from_utf8_lossy(body)).unwrap_or(Json::Null);
    if reply.at("error").at("reason").text() == Some("PREMIUM_REQUIRED") {
        return Failure::Network("Your account needs Spotify Premium.".into());
    }
    Failure::Network(match status {
        403 => "Spotify does not allow this for your account.".into(),
        404 => "Spotify could not find this.".into(),
        429 => "Spotify asks Spindle to slow down. Try again in a minute.".into(),
        _ => format!("Spotify answered with error {status}."),
    })
}

impl Spotify {
    pub fn new(folder: Folder, drive: PathBuf, account: Account) -> Self {
        let answer = oauth::answer(&folder, &drive, &account.client);
        Self { folder, account, access: None, unsaved: false, drive, answer, refused: false }
    }

    /// Prepares a sign-in on the owner's computer.
    pub fn offer_sign_in(&self) -> std::io::Result<()> {
        oauth::offer(&self.folder, &self.drive, &self.account.client)
    }

    /// The code from the computer is only good for a few minutes, so this does not wait for the
    /// first request. Returns false if Spotify could not be reached and it has to be tried again.
    pub fn finish_sign_in(&mut self) -> bool {
        self.redeem();
        self.answer.is_none()
    }

    fn redeem(&mut self) {
        let Some((sign_in, code)) = &self.answer else { return };
        // A code works once, so it is not sent into a connection that is only coming up.
        if !http::reachable() {
            return;
        }
        match sign_in.redeem(code) {
            Err(Failure::Network(_)) => return,
            Err(_) => {
                note("the sign-in code was refused");
                self.refused = true;
            }
            Ok(tokens) => {
                note("signed in");
                self.keep(tokens);
            }
        }
        self.answer = None;
        oauth::clear(&self.folder, &self.drive);
    }

    /// No sign-in works. This says why, if the owner has just tried.
    fn ask_again(&mut self) -> Failure {
        if std::mem::take(&mut self.refused) { Failure::Refused } else { Failure::Expired }
    }

    /// Spotify may stop accepting the old sign-in as soon as it hands out a new one, so the new
    /// one is used from now on and saving it is tried again until it works.
    fn keep(&mut self, tokens: Tokens) {
        let margin = Duration::from_secs(60);
        let until = Instant::now() + tokens.lifetime.saturating_sub(margin);
        self.access = Some((tokens.access, until));
        if tokens.refresh.is_some() && tokens.refresh != self.account.refresh {
            self.account.refresh = tokens.refresh;
            self.unsaved = true;
        }
        if let Err(error) = self.save() {
            note(&format!("the sign-in could not be saved yet: {error}"));
        }
    }

    fn save(&mut self) -> std::io::Result<()> {
        if self.unsaved {
            self.folder.save(&self.account)?;
            self.unsaved = false;
        }
        Ok(())
    }

    fn token(&mut self) -> Result<String, Failure> {
        let _ = self.save();
        self.redeem();
        if self.answer.is_some() {
            return Err(Failure::Network("Spindle can’t reach Spotify.".into()));
        }
        if let Some((token, until)) = &self.access
            && Instant::now() < *until
        {
            return Ok(token.clone());
        }
        let Some(refresh) = self.account.refresh.as_deref() else { return Err(self.ask_again()) };
        let tokens = match oauth::refresh(&self.account.client, refresh) {
            Err(Failure::Expired) => return Err(self.ask_again()),
            result => result?,
        };
        self.refused = false;
        let access = tokens.access.clone();
        self.keep(tokens);
        Ok(access)
    }

    fn call(&mut self, method: Method, path: &str, body: Option<&str>) -> Result<Json, Failure> {
        let mut renewed = false;
        let mut waited = false;
        loop {
            let token = self.token()?;
            let reply = http::send(&Request {
                method,
                url: &format!("{API}{path}"),
                token: Some(&token),
                body: body.map(|body| ("application/json", body)),
            })
            .map_err(|_| Failure::Network("Spindle can’t reach Spotify.".into()))?;
            match (reply.status, reply.retry_after) {
                (200..=299, _) => {
                    let text = String::from_utf8(reply.body).unwrap_or_default();
                    return Ok(Json::parse(&text).unwrap_or(Json::Null));
                }
                (401, _) if !renewed => {
                    renewed = true;
                    self.access = None;
                }
                (401, _) => return Err(Failure::Expired),
                (429, Some(wait)) if !waited && wait <= LONGEST_WAIT => {
                    waited = true;
                    std::thread::sleep(Duration::from_secs(wait));
                }
                (status, _) => return Err(unexpected(status, &reply.body)),
            }
        }
    }

    /// Collects every page of a list, up to `most` entries.
    fn all<T>(
        &mut self,
        path: &str,
        size: usize,
        most: usize,
        read: impl Fn(&Json) -> Option<T>,
    ) -> Result<Vec<T>, Failure> {
        let mut out = Vec::new();
        for offset in (0..most).step_by(size) {
            let page =
                self.call(Method::Get, &format!("{path}?limit={size}&offset={offset}"), None)?;
            out.extend(page.at("items").list().iter().filter_map(&read));
            if page.at("next").text().is_none() {
                break;
            }
        }
        Ok(out)
    }

    pub fn shelf(&mut self, shelf: Shelf) -> Result<Vec<Collection>, Failure> {
        match shelf {
            Shelf::Playlists => self.all("/me/playlists", 50, MAX_COLLECTIONS, playlist),
            Shelf::Albums => {
                self.all("/me/albums", 50, MAX_COLLECTIONS, |entry| album(entry.at("album")))
            }
            Shelf::Recent => {
                let page = self.call(Method::Get, "/me/player/recently-played?limit=50", None)?;
                let mut albums: Vec<Collection> = Vec::new();
                for found in page.at("items").list() {
                    if let Some(found) = album(found.at("track.album"))
                        && !albums.iter().any(|album| album.uri == found.uri)
                    {
                        albums.push(found);
                    }
                }
                Ok(albums)
            }
        }
    }

    pub fn tracks(&mut self, collection: &Collection) -> Result<Vec<Track>, Failure> {
        let mut parts = collection.uri.split(':').skip(1);
        let (kind, id) = (parts.next().unwrap_or(""), encode(parts.next().unwrap_or("")));
        match kind {
            "playlist" => self.all(&format!("/playlists/{id}/items"), 50, MAX_TRACKS, entry),
            "album" => self.all(&format!("/albums/{id}/tracks"), 50, MAX_TRACKS, track),
            _ => Err(unexpected(404, b"")),
        }
    }

    pub fn active_device(&mut self) -> Result<Option<String>, Failure> {
        let devices = self.call(Method::Get, "/me/player/devices", None)?;
        let active = devices.at("devices").list().iter().find(|d| d.at("is_active").is_true());
        Ok(active.map(|device| device.at("name").string()))
    }

    /// Starts a collection at one of its songs. Returns false when Spotify does not list the device.
    pub fn play(&mut self, device: &str, collection: &str, track: &str) -> Result<bool, Failure> {
        let devices = self.call(Method::Get, "/me/player/devices", None)?;
        let found =
            devices.at("devices").list().iter().find(|d| d.at("name").text() == Some(device));
        let Some(id) = found.and_then(|found| found.at("id").text()) else { return Ok(false) };
        let body = Json::object([
            ("context_uri", collection.into()),
            ("offset", Json::object([("uri", track.into())])),
        ]);
        let path = format!("/me/player/play?device_id={}", encode(id));
        self.call(Method::Put, &path, Some(&body.to_string()))?;
        Ok(true)
    }
}

fn count(total: u64) -> String {
    match total {
        1 => "1 song".into(),
        total => format!("{total} songs"),
    }
}

fn names(artists: &Json) -> String {
    let names: Vec<_> =
        artists.list().iter().filter_map(|artist| artist.at("name").text()).collect();
    names.join(", ")
}

fn playlist(json: &Json) -> Option<Collection> {
    let total = json.at("items.total").count().or(json.at("tracks.total").count());
    Some(Collection {
        uri: json.at("uri").text()?.to_owned(),
        title: json.at("name").string(),
        detail: total.map(count).unwrap_or_default(),
    })
}

fn album(json: &Json) -> Option<Collection> {
    Some(Collection {
        uri: json.at("uri").text()?.to_owned(),
        title: json.at("name").string(),
        detail: names(json.at("artists")),
    })
}

/// Playlist entries were renamed from `track` to `item`; removed songs are null in both.
fn entry(json: &Json) -> Option<Track> {
    track(json.at("item")).or_else(|| track(json.at("track")))
}

fn track(json: &Json) -> Option<Track> {
    Some(Track {
        uri: json.at("uri").text()?.to_owned(),
        title: json.at("name").string(),
        artist: names(json.at("artists")),
        length: Duration::from_millis(json.at("duration_ms").count().unwrap_or(0)),
        artwork: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_without_premium_is_told_so() {
        let said = |body: &[u8]| match unexpected(403, body) {
            Failure::Network(reason) => reason,
            _ => panic!(),
        };
        assert!(
            said(br#"{"error":{"status":403,"reason":"PREMIUM_REQUIRED"}}"#).contains("Premium")
        );
        assert!(!said(br#"{"error":{"status":403}}"#).contains("Premium"));
        assert!(!said(b"\xff not json").contains("Premium"));
    }

    #[test]
    fn a_new_sign_in_that_could_not_be_saved_is_saved_later() {
        let path = std::env::temp_dir().join(format!("spindle-unsaved-{}", std::process::id()));
        let folder = Folder::open(&path).unwrap();
        let account = Account { client: "client".into(), refresh: Some("old".into()) };
        let mut spotify = Spotify::new(folder, path.join("drive"), account);
        std::fs::remove_dir(&path).unwrap();
        let tokens = Tokens {
            access: "access".into(),
            refresh: Some("new".into()),
            lifetime: Duration::from_secs(3600),
        };
        spotify.keep(tokens);
        assert!(spotify.unsaved);
        let folder = Folder::open(&path).unwrap();
        assert_eq!(spotify.token().ok().as_deref(), Some("access"));
        assert_eq!(folder.account().unwrap().refresh.as_deref(), Some("new"));
        std::fs::remove_dir_all(&path).unwrap();
    }

    #[test]
    fn reads_old_and_new_playlist_shapes() {
        let new = Json::parse(r#"{"uri":"spotify:playlist:1","name":"A","items":{"total":1}}"#);
        let old = Json::parse(r#"{"uri":"spotify:playlist:2","name":"B","tracks":{"total":9}}"#);
        assert_eq!(playlist(&new.unwrap()).unwrap().detail, "1 song");
        assert_eq!(playlist(&old.unwrap()).unwrap().detail, "9 songs");
        let song = r#"{"uri":"spotify:track:3","name":"C","duration_ms":1500,"artists":[{"name":"D"},{"name":"E"}]}"#;
        for key in ["item", "track"] {
            let found = entry(&Json::parse(&format!("{{\"{key}\":{song}}}")).unwrap()).unwrap();
            assert_eq!((found.artist.as_str(), found.length.as_millis()), ("D, E", 1500));
        }
        assert_eq!(entry(&Json::parse(r#"{"item":null,"track":null}"#).unwrap()), None);
    }
}
