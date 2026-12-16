// SPDX-License-Identifier: GPL-3.0-or-later

//! The answers to Alpaca's questions about what the listener has at the service: the
//! songs they liked and the tracks of the albums they saved, a page at a time, their
//! playlists, the artists they follow, an artist's albums, the tracks of a playlist, an
//! album or an artist, a search, one track, and the stamp that says whether any of what
//! the listener has changed.
//!
//! What one question fetched the next finds in the store, also after the program was
//! started again:
//!
//! - every track ever named, by its id, so a track's metadata is asked for once;
//! - which tracks an album has, so a saved album is asked about once;
//! - the ids of the tracks the listener has, and the artists they follow, each with the
//!   service's mark of when they were read: the stamp is then a question each, whether
//!   anything changed since;
//! - the whole of the last answer to a question, which its later pages are cut from
//!   with nothing asked of the service.
//!
//! So a library of tens of thousands of tracks is one session for its first page and
//! none for the rest, and what a first listing fetched before it was stopped is not
//! fetched again.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use crate::lines::{self, Track};
use crate::read::{self, ALBUM, ARTIST, TRACK};
use crate::service::{Saved, Service, ARTISTS_SET, SAVED_SET};
use crate::store::Store;

/// The folder of the store all of this is kept in.
pub const FOLDER: &str = "library";
/// How many tracks or groups a page of an answer holds.
pub const PAGE: usize = 500;
/// How many tracks' metadata is asked for at once.
const BATCH: usize = 200;
/// How many pages of a context are read at most.
const MOST_PAGES: usize = 500;
/// How many pages are read of a list the service makes up as it is asked: it has no end.
const MADE_UP_PAGES: usize = 6;
/// How many tracks a search gives.
const FOUND: usize = 100;
/// How long the liked songs' ids are taken as they were last read.
const YOUNG: Duration = Duration::from_secs(120);

/// Every track ever named, a kept line each.
const KNOWN: &str = "library/known.txt";
/// The ids of the tracks the listener has, a line each: the liked songs, then the tracks
/// of the saved albums.
const LIKED: &str = "library/liked.txt";
/// The service's mark of when those were read.
const MARK: &str = "library/mark.txt";
/// How many batches of metadata are asked for between two times the tracks are kept.
const KEPT_EVERY: usize = 10;
/// Each album asked about so far, a line each: its id, then its tracks' ids.
const ALBUMS: &str = "library/albums.txt";
/// The artists the listener follows, a line each: the id, then the name.
const ARTISTS: &str = "library/artists.txt";
/// The service's mark of when those were read.
const ARTISTS_MARK: &str = "library/artists-mark.txt";

/// The tracks `uri` holds, in its order with repeats kept: its pages are read one after
/// the other, `most` at most. A page already read is not read again. A list the service
/// makes up as it is asked gives what it makes up now, its first pages.
///
/// # Errors
/// A page that cannot be read fails the whole: half a list is not given as the list.
pub fn walk(service: &dyn Service, uri: &str, most: usize) -> Result<Vec<String>, String> {
    let mut context = service.context(uri)?;
    let mut most = most;
    if let Some(url) = read::made_up(&context).map(str::to_string) {
        context = service.made_up(&url)?;
        most = most.min(MADE_UP_PAGES);
    }
    let mut tracks = Vec::new();
    let mut read_at: HashSet<String> = HashSet::new();
    let mut pages = 0;
    for page in read::pages(&context) {
        pages += 1;
        let (found, further) = read::page(page);
        tracks.extend(found);
        // what a page points on to is read before the page after it
        let mut waiting = further;
        waiting.reverse();
        while let Some(url) = waiting.pop() {
            if pages >= most || !read_at.insert(url.clone()) {
                continue;
            }
            pages += 1;
            let (found, further) = read::page(&service.page(&url)?);
            tracks.extend(found);
            waiting.extend(further.into_iter().rev());
        }
    }
    Ok(tracks)
}

/// Whether `id` is among the listener's saved tracks as last read; `None` when the
/// library has not been read yet.
pub fn is_liked(store: &Store, id: &str) -> Option<bool> {
    let kept = store.read(LIKED)?;
    Some(kept.lines().any(|line| line == id))
}

/// The tracks kept from earlier runs, by id.
fn known(store: &Store) -> HashMap<String, Track> {
    let kept = store.read(KNOWN).unwrap_or_default();
    let tracks = kept.lines().filter_map(Track::read);
    tracks.map(|track| (track.id.clone(), track)).collect()
}

/// The tracks at `uris`, in their order: what earlier runs kept of them, and for the
/// rest what the service says, which is kept. A track the service says nothing of is
/// left out. Each is known by the id it was asked for by, also where the service files
/// it under another.
pub fn named(service: &dyn Service, store: &Store, uris: &[String]) -> Result<Vec<Track>, String> {
    let mut known = known(store);
    let id = |uri: &str| uri.strip_prefix(TRACK).unwrap_or(uri).to_string();
    let mut asked = HashSet::new();
    let missing: Vec<String> = uris
        .iter()
        .filter(|uri| !known.contains_key(&id(uri)) && asked.insert(uri.as_str()))
        .cloned()
        .collect();
    let keep = |known: &HashMap<String, Track>| {
        let mut kept: Vec<&Track> = known.values().collect();
        kept.sort_by(|a, b| a.id.cmp(&b.id));
        let lines: Vec<String> = kept.into_iter().map(Track::kept).collect();
        store.keep(KNOWN, (lines.join("\n") + "\n").as_bytes())
    };
    for (at, batch) in missing.chunks(BATCH).enumerate() {
        // kept on the way, so a long listing that is stopped goes on from there
        if at > 0 && at % KEPT_EVERY == 0 {
            keep(&known)?;
        }
        for (uri, found) in service.tracks(batch)? {
            let read = read::track(&found).map(|track| Track {
                id: id(&uri),
                ..track
            });
            if let Some(track) = read.filter(|_| batch.contains(&uri)) {
                known.insert(track.id.clone(), track);
            }
        }
    }
    if !missing.is_empty() {
        keep(&known)?;
    }
    let tracks = uris.iter().filter_map(|uri| known.get(&id(uri)).cloned());
    Ok(tracks.collect())
}

/// The tracks of the albums at `albums`, in their order: as earlier runs kept them, and
/// for the rest as the service says, which is kept. An album the service says nothing of
/// has none.
fn album_tracks(
    service: &dyn Service,
    store: &Store,
    albums: &[String],
) -> Result<Vec<String>, String> {
    let kept = store.read(ALBUMS).unwrap_or_default();
    let mut known: HashMap<String, Vec<String>> = kept
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(album, tracks)| {
            let tracks = tracks.split_whitespace();
            (album.to_string(), tracks.map(str::to_string).collect())
        })
        .collect();
    let id = |uri: &str| uri.strip_prefix(ALBUM).unwrap_or(uri).to_string();
    let missing: Vec<String> = albums
        .iter()
        .filter(|album| !known.contains_key(&id(album)))
        .cloned()
        .collect();
    for batch in missing.chunks(BATCH) {
        for (uri, album) in service.albums(batch)? {
            let tracks = read::album_tracks(&album).into_iter();
            let ids = tracks.filter_map(|uri| uri.strip_prefix(TRACK).map(str::to_string));
            known.insert(id(&uri), ids.collect());
        }
    }
    if !missing.is_empty() {
        let mut lines: Vec<String> = known
            .iter()
            .map(|(album, tracks)| format!("{album}\t{}", tracks.join(" ")))
            .collect();
        lines.sort();
        store.keep(ALBUMS, (lines.join("\n") + "\n").as_bytes())?;
    }
    let of = |album: &String| known.get(&id(album)).cloned().unwrap_or_default();
    let tracks = albums.iter().flat_map(of);
    Ok(tracks.map(|id| format!("{TRACK}{id}")).collect())
}

/// The tracks the listener has, each once: the songs they liked, then the tracks of the
/// albums they saved. With `fresh` they are read from the service; without, as they were
/// read less than two minutes ago.
fn liked(service: &dyn Service, store: &Store, fresh: bool) -> Result<Vec<String>, String> {
    let young = store.age(LIKED).is_some_and(|age| age < YOUNG);
    if let Some(kept) = store.read(LIKED).filter(|_| young && !fresh) {
        let ids = kept.lines().filter(|id| !id.is_empty());
        return Ok(ids.map(|id| format!("{TRACK}{id}")).collect());
    }
    let Saved { uris: saved, mark } = service.saved(SAVED_SET)?;
    let albums: Vec<String> = saved
        .iter()
        .filter(|uri| uri.starts_with(ALBUM))
        .cloned()
        .collect();
    let mut liked: Vec<String> = saved
        .into_iter()
        .filter(|uri| read::is_track(uri))
        .collect();
    liked.extend(album_tracks(service, store, &albums)?);
    let mut once = HashSet::new();
    liked.retain(|uri| once.insert(uri.clone()));
    let ids: Vec<&str> = liked
        .iter()
        .filter_map(|uri| uri.strip_prefix(TRACK))
        .collect();
    store.keep(LIKED, (ids.join("\n") + "\n").as_bytes())?;
    store.keep(MARK, mark.as_bytes())?;
    Ok(liked)
}

/// The artists kept from an earlier run: each id with its name.
fn kept_artists(store: &Store) -> Vec<(String, String)> {
    let kept = store.read(ARTISTS).unwrap_or_default();
    let lines = kept.lines().filter_map(|line| line.split_once('\t'));
    lines
        .map(|(id, name)| (id.to_string(), name.to_string()))
        .collect()
}

/// The artists the listener follows, each once as its id and its name. With `fresh`
/// they are read from the service; without, as they were read less than two minutes
/// ago. A name an earlier run kept is not asked for again, and an artist the service
/// names no name for is left out.
fn followed(
    service: &dyn Service,
    store: &Store,
    fresh: bool,
) -> Result<Vec<(String, String)>, String> {
    let young = store.age(ARTISTS).is_some_and(|age| age < YOUNG);
    if young && !fresh {
        return Ok(kept_artists(store));
    }
    let Saved { uris, mark } = service.saved(ARTISTS_SET)?;
    let plain = |id: &&str| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric());
    let mut once = HashSet::new();
    let ids: Vec<&str> = uris
        .iter()
        .filter_map(|uri| uri.strip_prefix(ARTIST))
        .filter(plain)
        .filter(|id| once.insert(*id))
        .collect();
    let mut names: HashMap<String, String> = kept_artists(store).into_iter().collect();
    let missing: Vec<String> = ids
        .iter()
        .filter(|id| !names.contains_key(**id))
        .map(|id| format!("{ARTIST}{id}"))
        .collect();
    for batch in missing.chunks(BATCH) {
        for (uri, found) in service.artists(batch)? {
            let asked = uri.strip_prefix(ARTIST).filter(|_| batch.contains(&uri));
            if let Some(id) = asked.filter(|_| !found.name().is_empty()) {
                names.insert(
                    id.to_string(),
                    found.name().replace(['\t', '\n', '\r'], " "),
                );
            }
        }
    }
    let named = ids.into_iter().filter_map(|id| {
        let name = names.get(id)?.clone();
        Some((id.to_string(), name))
    });
    let followed: Vec<(String, String)> = named.collect();
    let lines: Vec<String> = followed
        .iter()
        .map(|(id, name)| format!("{id}\t{name}"))
        .collect();
    store.keep(ARTISTS, (lines.join("\n") + "\n").as_bytes())?;
    store.keep(ARTISTS_MARK, mark.as_bytes())?;
    Ok(followed)
}

/// The albums of the artist at `uri` as groups, in the order the service has them: the
/// albums, then the singles. An artist the service says nothing of has none.
fn albums_of(service: &dyn Service, uri: &str) -> Result<Vec<lines::Group>, String> {
    let asked = [uri.to_string()];
    let found = service.artists(&asked)?;
    let Some((_, artist)) = found.into_iter().find(|(at, _)| at == uri) else {
        return Ok(Vec::new());
    };
    let uris = read::artist_albums(&artist);
    let mut named = HashMap::new();
    for batch in uris.chunks(BATCH) {
        named.extend(service.albums(batch)?);
    }
    let albums = uris
        .iter()
        .filter_map(|uri| read::album(uri, named.get(uri)?, artist.name()));
    Ok(albums.collect())
}

/// The tracks of the artist at `uri`: those of its albums, then of its singles, each
/// album's together in the album's order, and a track that is on more than one of them
/// once. The service is asked for the artist and for its albums, a few questions
/// whatever the artist has, where its pages would be one question an album.
fn artist_tracks(service: &dyn Service, store: &Store, uri: &str) -> Result<Vec<String>, String> {
    let asked = [uri.to_string()];
    let found = service.artists(&asked)?;
    let Some((_, artist)) = found.into_iter().find(|(at, _)| at == uri) else {
        return Ok(Vec::new());
    };
    let mut tracks = album_tracks(service, store, &read::artist_albums(&artist))?;
    let mut once = HashSet::new();
    tracks.retain(|track| once.insert(track.clone()));
    Ok(tracks)
}

/// A text that is the same while `ids` are the same in the same order.
fn stamp(ids: &[String]) -> String {
    // FNV-1a over the ids, a line end after each
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in ids.iter().flat_map(|id| id.bytes().chain(*b"\n")) {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{}-{hash:016x}", ids.len())
}

/// `words` as the service's search address spells them: letters and digits as they are,
/// a space as `+`, anything else by its bytes.
fn spelled(words: &str) -> String {
    let mut spelled = String::new();
    for byte in words.trim().bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => {
                spelled.push(char::from(byte));
            }
            b' ' => spelled.push('+'),
            other => spelled.push_str(&format!("%{other:02X}")),
        }
    }
    spelled
}

/// Where the whole of the last answer about `what` is kept.
fn shown(what: &str) -> String {
    let plain: String = what
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!("library/shown/{plain}.txt")
}

/// Page `page` of `lines`, and `more` after it when another follows.
fn cut(lines: &[String], page: usize) -> String {
    let from = page.saturating_mul(PAGE).min(lines.len());
    let to = (from + PAGE).min(lines.len());
    let mut text: String = lines[from..to]
        .iter()
        .map(|line| format!("{line}\n"))
        .collect();
    if to < lines.len() {
        text.push_str("more\n");
    }
    text
}

/// Page `page` of the answer about `what`. Its first page works the answer out with
/// `whole` and keeps it; a later page is cut from what was kept, and works it out only
/// when nothing was.
fn paged(
    store: &Store,
    what: &str,
    page: usize,
    whole: impl FnOnce() -> Result<Vec<String>, String>,
) -> Result<String, String> {
    let kept = (page > 0).then(|| shown(what));
    if let Some(text) = kept.and_then(|kept| store.read(&kept)) {
        let lines: Vec<String> = text.lines().map(str::to_string).collect();
        return Ok(cut(&lines, page));
    }
    let lines = whole()?;
    store.keep(&shown(what), (lines.join("\n") + "\n").as_bytes())?;
    Ok(cut(&lines, page))
}

/// The lines that answer Alpaca's question of `kind` about `about`, page `page`.
///
/// # Errors
/// Says why the service could not be asked, in words for the listener.
pub fn answer(
    service: &dyn Service,
    store: &Store,
    kind: &str,
    about: &str,
    page: usize,
) -> Result<String, String> {
    let lines = |tracks: Vec<Track>| tracks.iter().map(Track::line).collect::<Vec<String>>();
    match kind {
        "tracks" if about.is_empty() => paged(store, "liked", page, || {
            let liked = liked(service, store, false)?;
            Ok(lines(named(service, store, &liked)?))
        }),
        "tracks" => {
            let uri = read::group_uri(about).ok_or("there is no such list")?;
            paged(store, about, page, || {
                let held = if uri.starts_with(ARTIST) {
                    artist_tracks(service, store, &uri)?
                } else {
                    walk(service, &uri, MOST_PAGES)?
                };
                Ok(lines(named(service, store, &held)?))
            })
        }
        "playlists" => paged(store, "playlists", page, || {
            let lists = read::playlists(&service.rootlist()?, &service.user()?);
            Ok(lists.iter().map(lines::Group::line).collect())
        }),
        "artists" => paged(store, "artists", page, || {
            let followed = followed(service, store, false)?;
            let groups = followed.into_iter().map(|(id, name)| lines::Group {
                id: format!("artist:{id}"),
                name,
                detail: String::new(),
                kind: "artist",
            });
            Ok(groups.map(|group| group.line()).collect())
        }),
        "albums" if !about.is_empty() => {
            let uri = read::group_uri(about).filter(|uri| uri.starts_with(ARTIST));
            let uri = uri.ok_or("there is no such artist")?;
            paged(store, &format!("albums {about}"), page, || {
                let albums = albums_of(service, &uri)?;
                Ok(albums.iter().map(lines::Group::line).collect())
            })
        }
        "search" if about.trim().is_empty() => Ok(String::new()),
        "search" => {
            let uri = format!("spotify:search:{}", spelled(about));
            let mut once = HashSet::new();
            let mut found = walk(service, &uri, 1)?;
            found.retain(|uri| once.insert(uri.clone()));
            found.truncate(FOUND);
            let tracks = named(service, store, &found)?;
            let groups = read::groups(&tracks);
            let groups = groups.iter().map(lines::Group::line);
            let all: Vec<String> = groups.chain(lines(tracks)).collect();
            Ok(cut(&all, 0))
        }
        "track" if read::is_track(&format!("{TRACK}{about}")) => {
            let tracks = named(service, store, &[format!("{TRACK}{about}")])?;
            Ok(cut(&lines(tracks), 0))
        }
        "stamp" => {
            // one question where the service can say that nothing changed since the
            // tracks were last read; all of them read again where it cannot
            let kept = store.read(MARK).zip(store.read(LIKED));
            let same = kept.and_then(|(mark, ids)| {
                let next = service.unchanged(SAVED_SET, mark.trim()).ok().flatten()?;
                let _ = store.keep(MARK, next.as_bytes());
                let ids = ids.lines().filter(|id| !id.is_empty());
                Some(ids.map(str::to_string).collect::<Vec<String>>())
            });
            let ids = match same {
                Some(ids) => ids,
                None => {
                    let liked = liked(service, store, true)?;
                    let ids = liked.iter().filter_map(|uri| uri.strip_prefix(TRACK));
                    ids.map(str::to_string).collect()
                }
            };
            // the artists the listener follows likewise
            let kept = store.read(ARTISTS_MARK).zip(store.read(ARTISTS));
            let same = kept.and_then(|(mark, _)| {
                let next = service.unchanged(ARTISTS_SET, mark.trim()).ok().flatten()?;
                let _ = store.keep(ARTISTS_MARK, next.as_bytes());
                Some(kept_artists(store))
            });
            let artists = match same {
                Some(artists) => artists,
                None => followed(service, store, true)?,
            };
            let artists = artists.into_iter().map(|(id, _)| format!("artist:{id}"));
            let all: Vec<String> = ids.into_iter().chain(artists).collect();
            Ok(format!("{}\n", lines::stamp(&stamp(&all))))
        }
        // the listener's albums are Alpaca's to group from the tracks
        _ => Ok(String::new()),
    }
}

/// The track with this id as an earlier run kept it, with nothing asked of the service.
pub fn kept(store: &Store, id: &str) -> Option<Track> {
    known(store).remove(id)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use librespot_protocol::context::Context;
    use librespot_protocol::context_page::ContextPage;
    use librespot_protocol::metadata;
    use librespot_protocol::playlist4_external::SelectedListContent;

    use super::*;

    /// A service that answers from what the test gave it, and notes what it was asked.
    #[derive(Default)]
    struct Recorded {
        contexts: HashMap<String, String>,
        pages: HashMap<String, String>,
        /// What the listener saved: tracks and albums.
        saved: Vec<String>,
        /// The artists the listener follows, and what each is called. One with no name
        /// here is one the service says nothing of.
        follows: Vec<String>,
        names: HashMap<String, String>,
        /// Tracks and albums the service says nothing of.
        silent: Vec<String>,
        /// The how-manieth question for tracks fails; none while 0.
        fails_at: std::cell::Cell<usize>,
        asked: RefCell<Vec<String>>,
    }

    impl Recorded {
        /// A context of `count` tracks named `<name>0`, `<name>1`, …, `a_page` on each of
        /// its pages, the first in the context itself.
        fn holding(mut self, uri: &str, name: &str, count: usize, a_page: usize) -> Recorded {
            let ids: Vec<String> = (0..count).map(|n| format!("{name}{n}")).collect();
            let chunks: Vec<&[String]> = ids.chunks(a_page).collect();
            for (at, chunk) in chunks.iter().enumerate() {
                let tracks: Vec<String> = chunk
                    .iter()
                    .map(|id| format!(r#"{{"uri": "{TRACK}{id}"}}"#))
                    .collect();
                let next = if at + 1 < chunks.len() {
                    format!(r#""nextPageUrl": "hm://{uri}/{}", "#, at + 1)
                } else {
                    String::new()
                };
                let page = format!(r#"{{{next}"tracks": [{}]}}"#, tracks.join(", "));
                if at == 0 {
                    let context = format!(r#"{{"uri": "{uri}", "pages": [{page}]}}"#);
                    self.contexts.insert(uri.to_string(), context);
                } else {
                    self.pages.insert(format!("hm://{uri}/{at}"), page);
                }
            }
            self
        }

        /// The listener liked `count` tracks named `<name>0`, `<name>1`, ….
        fn liking(mut self, name: &str, count: usize) -> Recorded {
            self.saved
                .extend((0..count).map(|n| format!("{TRACK}{name}{n}")));
            self
        }

        fn asked(&self, what: &str) -> usize {
            let asked = self.asked.borrow();
            asked.iter().filter(|a| a.starts_with(what)).count()
        }
    }

    impl Service for Recorded {
        fn user(&self) -> Result<String, String> {
            Ok("listener".into())
        }

        fn context(&self, uri: &str) -> Result<Context, String> {
            self.asked.borrow_mut().push(format!("context {uri}"));
            let json = self.contexts.get(uri).ok_or("no such context")?;
            protobuf_json_mapping::parse_from_str::<Context>(json).map_err(|e| e.to_string())
        }

        fn made_up(&self, url: &str) -> Result<Context, String> {
            self.asked.borrow_mut().push(format!("made up {url}"));
            let json = self.contexts.get(url).ok_or("no such list")?;
            protobuf_json_mapping::parse_from_str::<Context>(json).map_err(|e| e.to_string())
        }

        fn page(&self, url: &str) -> Result<ContextPage, String> {
            self.asked.borrow_mut().push(format!("page {url}"));
            let json = self.pages.get(url).ok_or("the page is gone")?;
            protobuf_json_mapping::parse_from_str::<ContextPage>(json).map_err(|e| e.to_string())
        }

        fn tracks(&self, uris: &[String]) -> Result<Vec<(String, metadata::Track)>, String> {
            self.asked
                .borrow_mut()
                .push(format!("tracks {}", uris.len()));
            if self.asked("tracks") == self.fails_at.get() {
                return Err("the service is away".into());
            }
            let said = uris.iter().filter(|uri| !self.silent.contains(uri));
            let tracks = said.map(|uri| {
                let id = uri.strip_prefix(TRACK).unwrap();
                let mut track = metadata::Track::new();
                // the service files it under another address than it was asked by
                track.set_canonical_uri(format!("{TRACK}other{id}"));
                track.set_name(format!("Song {id}"));
                track.set_duration(180_000);
                let mut artist = metadata::Artist::new();
                artist.set_name("The Band".into());
                artist.set_gid(vec![1; 16]);
                track.artist.push(artist);
                let album = track.album.mut_or_insert_default();
                album.set_name("An Album".into());
                album.set_gid(vec![2; 16]);
                (uri.clone(), track)
            });
            Ok(tracks.collect())
        }

        fn albums(&self, uris: &[String]) -> Result<Vec<(String, metadata::Album)>, String> {
            self.asked
                .borrow_mut()
                .push(format!("albums {}", uris.len()));
            let said = uris.iter().filter(|uri| !self.silent.contains(uri));
            // an album of two tracks, whose ids come from the last letter of the album's
            let albums = said.map(|uri| {
                let letter = uri.bytes().last().unwrap();
                let mut disc = metadata::Disc::new();
                for byte in [letter, letter + 1] {
                    let mut track = metadata::Track::new();
                    track.set_gid(vec![byte; 16]);
                    disc.track.push(track);
                }
                let mut album = metadata::Album::new();
                album.disc.push(disc);
                album.set_name(format!("Album {}", &uri[uri.len() - 4..]));
                (uri.clone(), album)
            });
            Ok(albums.collect())
        }

        fn artists(&self, uris: &[String]) -> Result<Vec<(String, metadata::Artist)>, String> {
            self.asked
                .borrow_mut()
                .push(format!("artists {}", uris.len()));
            // an artist with an album of two releases and a single
            let artists = uris.iter().filter_map(|uri| {
                let mut artist = metadata::Artist::new();
                artist.set_name(self.names.get(uri)?.clone());
                let album = |byte: u8| {
                    let mut album = metadata::Album::new();
                    album.set_gid(vec![byte; 16]);
                    album
                };
                let mut albums = metadata::AlbumGroup::new();
                albums.album.extend([album(7), album(8)]);
                let mut singles = metadata::AlbumGroup::new();
                singles.album.push(album(9));
                artist.album_group.push(albums);
                artist.single_group.push(singles);
                Some((uri.clone(), artist))
            });
            Ok(artists.collect())
        }

        fn saved(&self, set: &str) -> Result<Saved, String> {
            let (said, held) = match set {
                SAVED_SET => ("saved", &self.saved),
                _ => ("followed", &self.follows),
            };
            self.asked.borrow_mut().push(said.into());
            // the mark is how much is held: with more or less, it is another
            Ok(Saved {
                uris: held.clone(),
                mark: held.len().to_string(),
            })
        }

        fn unchanged(&self, set: &str, mark: &str) -> Result<Option<String>, String> {
            let (said, held) = match set {
                SAVED_SET => ("changed?", &self.saved),
                _ => ("other artists?", &self.follows),
            };
            self.asked.borrow_mut().push(said.into());
            let same = mark == held.len().to_string();
            Ok(same.then(|| mark.to_string()))
        }

        fn rootlist(&self) -> Result<SelectedListContent, String> {
            self.asked.borrow_mut().push("rootlist".into());
            let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/recorded/rootlist.json");
            let text = std::fs::read_to_string(file).unwrap();
            protobuf_json_mapping::parse_from_str::<SelectedListContent>(&text)
                .map_err(|e| e.to_string())
        }
    }

    fn scratch(name: &str) -> Store {
        let folder =
            std::env::temp_dir().join(format!("source-library-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        Store::at(&folder)
    }

    fn ids(answer: &str) -> Vec<String> {
        let tracks = answer.lines().filter_map(Track::read);
        tracks.map(|track| track.id).collect()
    }

    #[test]
    fn the_liked_songs_come_a_page_at_a_time_with_one_look_at_the_service() {
        let store = scratch("liked");
        let service = Recorded::default().liking("s", 1203);
        let first = answer(&service, &store, "tracks", "", 0).unwrap();
        assert_eq!(ids(&first).len(), 500);
        assert_eq!(ids(&first)[0], "s0");
        assert!(first.ends_with("more\n"));
        // each line is one Alpaca reads: the track by the id it was asked for by
        assert!(first.starts_with("track\ts0\tSong s0\tThe Band\tAn Album\t180000\t"));
        // one look at what is saved, and the tracks 200 at a time
        assert_eq!((service.asked("saved"), service.asked("tracks")), (1, 7));
        // the later pages are cut from what was kept: nothing more is asked
        let second = answer(&service, &store, "tracks", "", 1).unwrap();
        let third = answer(&service, &store, "tracks", "", 2).unwrap();
        assert_eq!(ids(&second)[0], "s500");
        assert!(second.ends_with("more\n") && !third.ends_with("more\n"));
        assert_eq!(ids(&third).len(), 203);
        assert_eq!(answer(&service, &store, "tracks", "", 3).unwrap(), "");
        assert_eq!(service.asked.borrow().len(), 8);
        // listed again within two minutes: the ids as they were read, the tracks as kept
        answer(&service, &store, "tracks", "", 0).unwrap();
        assert_eq!(service.asked.borrow().len(), 8);
    }

    #[test]
    fn the_stamp_is_the_same_until_the_liked_songs_change() {
        let store = scratch("stamp");
        let service = Recorded::default().liking("s", 5);
        let before = answer(&service, &store, "stamp", "", 0).unwrap();
        assert!(before.starts_with("stamp\t5-"), "{before}");
        assert_eq!(answer(&service, &store, "stamp", "", 0).unwrap(), before);
        // the second stamp is a question for the tracks and one for the artists, whether
        // anything changed; and the listing after a stamp does not look again
        assert_eq!((service.asked("saved"), service.asked("changed?")), (1, 1));
        assert_eq!(
            (service.asked("followed"), service.asked("other artists?")),
            (1, 1)
        );
        answer(&service, &store, "tracks", "", 0).unwrap();
        assert_eq!(service.asked.borrow().len(), 5);
        let more = Recorded::default().liking("s", 6);
        assert_ne!(answer(&more, &store, "stamp", "", 0).unwrap(), before);
        // and the track that came is all that is asked for
        answer(&more, &store, "tracks", "", 0).unwrap();
        assert_eq!(*more.asked.borrow().last().unwrap(), "tracks 1");
    }

    /// A service where the listener follows the artists `names`, by ids `a0`, `a1`, ….
    fn following(names: &[&str]) -> Recorded {
        let mut service = Recorded::default();
        for (at, name) in names.iter().enumerate() {
            let uri = format!("{ARTIST}a{at}");
            service.follows.push(uri.clone());
            if !name.is_empty() {
                service.names.insert(uri, (*name).to_string());
            }
        }
        service
    }

    #[test]
    fn the_artists_followed_are_listed_and_a_name_is_asked_for_once() {
        let store = scratch("artists");
        let service = following(&["The Band", "", "Solo"]);
        let said = answer(&service, &store, "artists", "", 0).unwrap();
        // the one the service names no name for is left out
        assert_eq!(
            said,
            "group\tartist:a0\tThe Band\t\tartist\ngroup\tartist:a2\tSolo\t\tartist\n"
        );
        assert_eq!(service.asked("artists"), 1);
        // the stamp counts them with the tracks, and is another when one more is followed
        let before = answer(&service, &store, "stamp", "", 0).unwrap();
        // also the second time, when the empty list of liked songs is read as it was kept
        assert!(before.starts_with("stamp\t2-"), "{before}");
        assert_eq!(answer(&service, &store, "stamp", "", 0).unwrap(), before);
        assert_eq!(service.asked("other artists?"), 2);
        let more = following(&["The Band", "", "Solo", "New"]);
        assert_ne!(answer(&more, &store, "stamp", "", 0).unwrap(), before);
        // only the names not kept yet were asked for: the new one, and the one that had none
        assert_eq!(*more.asked.borrow().last().unwrap(), "artists 2");
        let said = answer(&more, &store, "artists", "", 0).unwrap();
        assert!(
            said.ends_with("group\tartist:a3\tNew\t\tartist\n"),
            "{said}"
        );
    }

    #[test]
    fn an_artists_albums_come_each_once_the_albums_before_the_singles() {
        let store = scratch("artist-albums");
        let service = following(&["The Band"]);
        let said = answer(&service, &store, "albums", "artist:a0", 0).unwrap();
        let rows: Vec<Vec<&str>> = said.lines().map(|l| l.split('\t').collect()).collect();
        // of the album's two releases the first, then the single; who they are by is the
        // artist where the album names nobody
        assert_eq!(rows.len(), 2);
        assert!(rows[0][1].starts_with("album:") && rows[0][1] != rows[1][1]);
        assert_eq!((rows[0][3], rows[0][4]), ("The Band", "album"));
        assert_eq!(service.asked("albums"), 1);
        // an artist the service does not know has none; what is no artist is refused
        let none = answer(&service, &store, "albums", "artist:zz", 0).unwrap();
        assert_eq!(none, "");
        assert!(answer(&service, &store, "albums", "album:a0", 0).is_err());
        // the listener's own albums are Alpaca's to group from the tracks
        assert_eq!(answer(&service, &store, "albums", "", 0).unwrap(), "");
    }

    #[test]
    fn an_artists_tracks_are_those_of_its_albums_and_no_page_is_asked_for() {
        let store = scratch("artist-tracks");
        let service = following(&["The Band"]);
        let said = answer(&service, &store, "tracks", "artist:a0", 0).unwrap();
        // the album's tracks, then the single's, each once
        let ids = ids(&said);
        assert!(ids.len() >= 2, "{ids:?}");
        let once: HashSet<&String> = ids.iter().collect();
        assert_eq!(once.len(), ids.len());
        // the artist, its albums in one question, and the tracks' names
        assert_eq!(service.asked("artists"), 1);
        assert_eq!(service.asked("albums"), 1);
        assert_eq!(service.asked("context") + service.asked("page"), 0);
        // an artist the service does not know has none
        assert_eq!(
            answer(&service, &store, "tracks", "artist:zz", 0).unwrap(),
            ""
        );
    }

    #[test]
    fn a_list_the_service_makes_up_gives_what_it_makes_up_now() {
        let store = scratch("made-up");
        // the list holds no tracks and says where it is made up: there, two tracks a
        // page, page after page
        let mut service = Recorded::default().holding("hm://made/up", "m", 60, 2);
        service.contexts.insert(
            "spotify:playlist:dj".into(),
            r#"{"metadata": {"lexicon_context_url": "hm://made/up"}, "pages": [{}]}"#.into(),
        );
        let list = answer(&service, &store, "tracks", "playlist:dj", 0).unwrap();
        // its first pages: it would go on
        assert_eq!(ids(&list).len(), 2 * MADE_UP_PAGES);
        assert_eq!(ids(&list)[..3], ["m0", "m1", "m2"]);
        assert_eq!(service.asked("made up"), 1);
        // a list that holds tracks is read as it is, whatever it says of itself
        service.contexts.insert(
            "spotify:playlist:day".into(),
            format!(
                r#"{{"metadata": {{"lexicon_context_url": "hm://made/up"}},
                "pages": [{{"tracks": [{{"uri": "{TRACK}d"}}]}}]}}"#
            ),
        );
        let list = answer(&service, &store, "tracks", "playlist:day", 0).unwrap();
        assert_eq!(ids(&list), ["d"]);
        assert_eq!(service.asked("made up"), 1);
    }

    #[test]
    fn a_playlist_keeps_its_repeats_and_leaves_out_what_the_service_does_not_know() {
        let store = scratch("list");
        let mut service = Recorded::default();
        service.contexts.insert(
            "spotify:playlist:abc".into(),
            format!(
                r#"{{"pages": [{{"tracks": [{{"uri": "{TRACK}a"}}, {{"uri": "{TRACK}gone"}},
                {{"uri": "{TRACK}b"}}, {{"uri": "{TRACK}a"}}, {{"uri": "spotify:episode:e"}}]}}]}}"#
            ),
        );
        service.silent.push(format!("{TRACK}gone"));
        let list = answer(&service, &store, "tracks", "playlist:abc", 0).unwrap();
        assert_eq!(ids(&list), ["a", "b", "a"]);
        // the same track is asked for once
        assert_eq!(*service.asked.borrow().last().unwrap(), "tracks 3");
        assert!(answer(&service, &store, "tracks", "user:somebody", 0).is_err());
        // the listener's playlists, from the recorded rootlist
        let lists = answer(&service, &store, "playlists", "", 0).unwrap();
        assert_eq!(
            lists,
            "group\tplaylist:0examplePlaylist000001\tDriving\t151 tracks\tplaylist\n\
             group\tplaylist:37i9dQZF1EYkqdzj48dyYq\tDJ\tby spotify\tplaylist\n"
        );
    }

    #[test]
    fn a_search_gives_tracks_and_the_albums_and_artists_among_them() {
        let store = scratch("search");
        let service =
            Recorded::default().holding("spotify:search:caf%C3%A9+del+mar", "f", 150, 150);
        let found = answer(&service, &store, "search", " café del mar ", 0).unwrap();
        assert_eq!(ids(&found).len(), 100);
        assert!(!found.contains("more"));
        let groups: Vec<&str> = found.lines().filter(|l| l.starts_with("group")).collect();
        assert_eq!(groups.len(), 2);
        assert!(
            groups[0].starts_with("group\tartist:") && groups[0].ends_with("\tThe Band\t\tartist")
        );
        assert!(groups[1].ends_with("\tAn Album\tThe Band\talbum"));
        // nothing to look for asks nothing
        assert_eq!(answer(&service, &store, "search", "  ", 0).unwrap(), "");
        // one track, from what the search kept
        let asked = service.asked.borrow().len();
        let one = answer(&service, &store, "track", "f7", 0).unwrap();
        assert_eq!(ids(&one), ["f7"]);
        assert_eq!(service.asked.borrow().len(), asked);
        assert_eq!(kept(&store, "f7").unwrap().title, "Song f7");
        assert_eq!(answer(&service, &store, "track", "no/such", 0).unwrap(), "");
        assert_eq!(answer(&service, &store, "albums", "", 0).unwrap(), "");
    }

    #[test]
    fn a_page_that_cannot_be_read_fails_the_whole_listing() {
        let store = scratch("broken");
        let mut service = Recorded::default().holding("spotify:playlist:long", "s", 9, 3);
        service.pages.remove("hm://spotify:playlist:long/2");
        assert_eq!(
            answer(&service, &store, "tracks", "playlist:long", 0),
            Err("the page is gone".into())
        );
        // and nothing of it is kept as the answer
        assert_eq!(
            answer(&service, &store, "tracks", "playlist:long", 1),
            Err("the page is gone".into())
        );
    }

    #[test]
    fn the_tracks_of_saved_albums_are_the_listeners_too_and_an_album_is_asked_about_once() {
        let store = scratch("albums");
        let track = |byte: u8| {
            read::album_tracks(&{
                let mut album = metadata::Album::new();
                let mut disc = metadata::Disc::new();
                let mut on = metadata::Track::new();
                on.set_gid(vec![byte; 16]);
                disc.track.push(on);
                album.disc.push(disc);
                album
            })[0]
                .clone()
        };
        let id = |byte: u8| track(byte).strip_prefix(TRACK).unwrap().to_string();
        let mut service = Recorded::default().liking("s", 2);
        // two saved albums, one the service says nothing of, and a liked song that is
        // on the first album too
        service.saved.push(format!("{ALBUM}albumA"));
        service.saved.push(format!("{ALBUM}albumQ"));
        service.saved.push(track(b'B'));
        service.silent.push(format!("{ALBUM}albumQ"));
        let all = answer(&service, &store, "tracks", "", 0).unwrap();
        // the liked songs first, then the album's tracks, each once
        assert_eq!(
            ids(&all),
            ["s0".to_string(), "s1".into(), id(b'B'), id(b'A')]
        );
        assert_eq!(service.asked("albums"), 1);
        let before = answer(&service, &store, "stamp", "", 0).unwrap();
        assert!(before.starts_with("stamp\t4-"));
        assert_eq!((service.asked("saved"), service.asked("changed?")), (1, 1));
        // an album saved more is another stamp; the album that is known is not asked
        // about again, the silent one is
        service.saved.push(format!("{ALBUM}albumX"));
        let after = answer(&service, &store, "stamp", "", 0).unwrap();
        assert!(after.starts_with("stamp\t6-") && after != before);
        assert!(service
            .asked
            .borrow()
            .iter()
            .any(|asked| asked == "albums 2"));
    }

    #[test]
    fn a_long_listing_that_is_stopped_goes_on_from_what_it_kept() {
        let store = scratch("stopped");
        let service = Recorded::default().liking("s", 2500);
        // the service goes away at the twelfth batch of 200
        service.fails_at.set(12);
        assert_eq!(
            answer(&service, &store, "tracks", "", 0),
            Err("the service is away".into())
        );
        assert!(kept(&store, "s1999").is_some() && kept(&store, "s2000").is_none());
        // the next try asks for the 500 it has not got
        service.fails_at.set(0);
        let before = service.asked("tracks");
        let all = answer(&service, &store, "tracks", "", 0).unwrap();
        assert_eq!(ids(&all).len(), 500);
        assert_eq!(service.asked("tracks") - before, 3);
        assert_eq!(
            ids(&answer(&service, &store, "tracks", "", 4).unwrap()).len(),
            500
        );
    }

    #[test]
    #[ignore = "a measurement, run by hand"]
    fn a_large_library_is_timed() {
        let store = scratch("large");
        let mut service = Recorded::default().liking("s", 60_000);
        service
            .saved
            .extend((0..3000).map(|n| format!("{ALBUM}album{n}")));
        let timed = |what: &str, about: &str, page: usize| {
            let from = std::time::Instant::now();
            let answer = answer(&service, &store, what, about, page).unwrap();
            println!(
                "{what} page {page}: {:?}, {} lines",
                from.elapsed(),
                answer.lines().count()
            );
        };
        timed("tracks", "", 0);
        timed("tracks", "", 100);
        timed("stamp", "", 0);
        timed("tracks", "", 0);
        let from = std::time::Instant::now();
        let _ = kept(&store, "s59999");
        println!("one kept track looked up: {:?}", from.elapsed());
        for name in [KNOWN, LIKED, ALBUMS] {
            println!(
                "{name}: {} bytes",
                std::fs::metadata(store.file(name)).unwrap().len()
            );
        }
        println!(
            "asked: saved {}, tracks {}, albums {}",
            service.asked("saved"),
            service.asked("tracks"),
            service.asked("albums")
        );
    }

    #[test]
    fn a_context_that_points_at_itself_is_read_once() {
        let mut service = Recorded::default();
        service.contexts.insert(
            "spotify:album:x".into(),
            r#"{"pages": [{"pageUrl": "hm://one"}, {"tracks": [{"uri": "spotify:track:z"}]}]}"#
                .into(),
        );
        service.pages.insert(
            "hm://one".into(),
            format!(r#"{{"nextPageUrl": "hm://one", "tracks": [{{"uri": "{TRACK}y"}}]}}"#),
        );
        let held = walk(&service, "spotify:album:x", MOST_PAGES).unwrap();
        assert_eq!(held, [format!("{TRACK}y"), format!("{TRACK}z")]);
        assert_eq!(service.asked("page"), 1);
        // no more pages are read than asked for
        let long = Recorded::default().holding("spotify:search:a", "f", 10, 2);
        assert_eq!(walk(&long, "spotify:search:a", 1).unwrap().len(), 2);
    }

    #[test]
    fn words_are_spelled_for_the_search_address() {
        assert_eq!(spelled("a b"), "a+b");
        assert_eq!(spelled("AC/DC & co."), "AC%2FDC+%26+co.");
        assert_eq!(stamp(&[]), "0-cbf29ce484222325");
    }
}
