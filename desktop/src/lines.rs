// SPDX-License-Identifier: GPL-3.0-or-later

//! The lines Alpaca reads from a source: a track, a group, a stamp, `more`, and what is
//! said of the account. The parts of a line have tabs between them, so a tab or a line
//! end inside a part is written as a space.

/// One track, as Alpaca files it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Track {
    /// The service's id for it, in base 62.
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub length_ms: i64,
    /// Its number on the album; 0 when not known.
    pub number: i64,
    /// The disc of the album it is on; 0 when not known.
    pub disc: i64,
    /// The year the album came out; 0 when not known.
    pub year: i64,
    /// Who the album is by, where that is not the track's artist.
    pub album_artist: String,
    /// The service's id for the cover of its album, in hex; empty when it has none.
    pub cover: String,
    /// The service's ids for its album and its artist, in base 62; empty when not known.
    pub album_id: String,
    pub artist_id: String,
}

/// Something that holds tracks: a playlist, an album, an artist.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Group {
    /// What its tracks are asked for with.
    pub id: String,
    pub name: String,
    /// A word more about it: who an album is by, how many tracks a playlist has.
    pub detail: String,
    /// What it is: `album`, `artist` or `playlist`.
    pub kind: &'static str,
}

/// A part of a line: no tab and no line end in it.
fn part(text: &str) -> String {
    text.replace(['\t', '\n', '\r'], " ")
}

impl Track {
    /// The track as Alpaca reads it: `track`, its id, title, artist, album, milliseconds,
    /// number, disc, year, genre (never known here) and who the album is by.
    pub fn line(&self) -> String {
        let number = |n: i64| if n > 0 { n.to_string() } else { String::new() };
        [
            "track".to_string(),
            part(&self.id),
            part(&self.title),
            part(&self.artist),
            part(&self.album),
            self.length_ms.max(0).to_string(),
            number(self.number),
            number(self.disc),
            number(self.year),
            String::new(),
            part(&self.album_artist),
        ]
        .join("\t")
    }

    /// The track as this program keeps it between runs: its line for Alpaca, and after it
    /// the ids of its cover, its album and its artist.
    pub fn kept(&self) -> String {
        let ids = [&self.cover, &self.album_id, &self.artist_id].map(|id| part(id));
        format!("{}\t{}", self.line(), ids.join("\t"))
    }

    /// A track from a line [`Track::kept`] wrote; `None` for any other line.
    pub fn read(line: &str) -> Option<Track> {
        let parts: Vec<&str> = line.trim_end_matches('\r').split('\t').collect();
        if parts.first() != Some(&"track") || parts.len() < 3 {
            return None;
        }
        let text = |n: usize| parts.get(n).copied().unwrap_or("").to_string();
        let number = |n: usize| parts.get(n).and_then(|p| p.parse().ok()).unwrap_or(0);
        Some(Track {
            id: text(1),
            title: text(2),
            artist: text(3),
            album: text(4),
            length_ms: number(5),
            number: number(6),
            disc: number(7),
            year: number(8),
            album_artist: text(10),
            cover: text(11),
            album_id: text(12),
            artist_id: text(13),
        })
    }
}

impl Group {
    /// The group as Alpaca reads it: `group`, its id, name, detail and kind.
    pub fn line(&self) -> String {
        format!(
            "group\t{}\t{}\t{}\t{}",
            part(&self.id),
            part(&self.name),
            part(&self.detail),
            self.kind
        )
    }
}

/// The line that says the listener is signed in as `who`, or with `None` that nobody is.
pub fn account(who: Option<&str>) -> String {
    match who {
        Some(who) => format!("account\tin\t{}", part(who)),
        None => "account\tout".to_string(),
    }
}

/// The line that asks Alpaca to open `page` in the listener's browser.
pub fn open(page: &str) -> String {
    format!("open\t{}", part(page))
}

/// The line that has Alpaca tell the listener `text`.
pub fn say(text: &str) -> String {
    format!("say\t{}", part(text))
}

/// The line that says the source's stamp.
pub fn stamp(text: &str) -> String {
    format!("stamp\t{}", part(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song() -> Track {
        Track {
            id: "4uLU6hMCjMI75M1A2tKUQC".into(),
            title: "A\tSong".into(),
            artist: "Somebody".into(),
            album: "An Album".into(),
            length_ms: 183_000,
            number: 4,
            disc: 1,
            year: 1999,
            album_artist: "Various Artists".into(),
            cover: "ab67616d0000b273".into(),
            album_id: "4aawyAB9vmqN3uQ7FjRGTy".into(),
            artist_id: "0TnOYISbd1XYRBk9myaseg".into(),
        }
    }

    #[test]
    fn a_track_is_one_line_with_a_tab_between_its_parts() {
        assert_eq!(
            song().line(),
            "track\t4uLU6hMCjMI75M1A2tKUQC\tA Song\tSomebody\tAn Album\t183000\t4\t1\t1999\t\tVarious Artists"
        );
        // what is not known is left empty, not written as 0
        let bare = Track {
            id: "x".into(),
            title: "Bare".into(),
            ..Track::default()
        };
        assert_eq!(bare.line(), "track\tx\tBare\t\t\t0\t\t\t\t\t");
    }

    #[test]
    fn a_kept_track_is_read_back_with_its_cover() {
        let kept = song().kept();
        let read = Track::read(&kept).unwrap();
        assert_eq!(read.cover, "ab67616d0000b273");
        assert_eq!(read.title, "A Song");
        assert_eq!(
            Track {
                title: "A\tSong".into(),
                ..read
            },
            song()
        );
        assert_eq!(Track::read("group\tg\tName"), None);
        assert_eq!(Track::read("track\tonly-an-id"), None);
    }

    #[test]
    fn the_other_lines() {
        let list = Group {
            id: "p1".into(),
            name: "Road\nTrip".into(),
            detail: "12 tracks".into(),
            kind: "playlist",
        };
        assert_eq!(list.line(), "group\tp1\tRoad Trip\t12 tracks\tplaylist");
        assert_eq!(account(Some("A Listener")), "account\tin\tA Listener");
        assert_eq!(account(None), "account\tout");
        assert_eq!(
            open("https://example.org/in"),
            "open\thttps://example.org/in"
        );
        assert_eq!(say("Type 1234"), "say\tType 1234");
        assert_eq!(stamp("abc"), "stamp\tabc");
    }
}
