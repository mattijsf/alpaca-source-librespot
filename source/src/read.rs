// SPDX-License-Identifier: GPL-3.0-or-later

//! The service's answers read into what Alpaca is told: a track's metadata into a
//! track, a page of a context into the tracks it names, the listener's rootlist into
//! playlists. Every part of an answer may be missing, and what is missing is left empty.

use std::collections::BTreeMap;

use alpaca_sources::{
    ArtworkRef, ArtworkRole, EditCapabilities, TechnicalInfo, TrackDetail, TrackStats, SAMPLE_RATE,
};
use librespot_core::{FileId, SpotifyId};
use librespot_protocol::context::Context;
use librespot_protocol::context_page::ContextPage;
use librespot_protocol::metadata;
use librespot_protocol::playlist4_external::SelectedListContent;

use crate::lines::{Group, Track};

/// What a track's address starts with.
pub const TRACK: &str = "spotify:track:";
/// What a context says of itself under this name: where the list it makes up is asked for.
const MADE_UP_AT: &str = "lexicon_context_url";
/// What a playlist's address starts with.
const PLAYLIST: &str = "spotify:playlist:";

/// The id in base 62 of what the service knows by these 16 bytes; empty for any other
/// bytes.
fn id(gid: &[u8]) -> String {
    SpotifyId::from_raw(gid).map_or(String::new(), |id| id.to_base62())
}

/// The widest image in `images`, as `(hex file id, width, height)`.
fn widest_image(images: &[metadata::Image]) -> Option<(String, u32, u32)> {
    let widest = images
        .iter()
        .filter(|image| !image.file_id().is_empty())
        // the first of the widest: a later one has to be wider to take its place
        .fold(None::<&metadata::Image>, |best, image| match best {
            Some(best) if best.width() >= image.width() => Some(best),
            _ => Some(image),
        })?;
    let hex = FileId::from(widest.file_id()).to_base16();
    let width = u32::try_from(widest.width()).unwrap_or(0);
    let height = u32::try_from(widest.height()).unwrap_or(0);
    Some((hex, width, height))
}

/// The widest cover image of an album, as `(hex file id, width, height)`.
pub fn cover_image(album: &metadata::Album) -> Option<(String, u32, u32)> {
    widest_image(&album.cover_group.image).or_else(|| widest_image(&album.cover))
}

/// The widest portrait image of an artist, as `(hex file id, width, height)`.
pub fn portrait_image(artist: &metadata::Artist) -> Option<(String, u32, u32)> {
    widest_image(&artist.portrait_group.image).or_else(|| widest_image(&artist.portrait))
}

/// The id of an album's cover among the service's pictures: the widest picture the
/// album has. Empty for an album with none.
pub fn cover(album: &metadata::Album) -> String {
    cover_image(album).map_or(String::new(), |(hex, _, _)| hex)
}

/// A track's metadata as Alpaca files it; `None` for one with no id at all.
///
/// The artist is the track's first, or with none the album's. Who the album is by is
/// said only where that is somebody else. The cover is the widest picture the album has.
pub fn track(found: &metadata::Track) -> Option<Track> {
    let named = found.canonical_uri().strip_prefix(TRACK).unwrap_or("");
    let own = if named.is_empty() {
        id(found.gid())
    } else {
        named.to_string()
    };
    if own.is_empty() {
        return None;
    }
    let album = found.album.get_or_default();
    let by = album.artist.first();
    let artist = found.artist.first().or(by);
    let name = |artist: Option<&metadata::Artist>| artist.map_or("", |a| a.name()).to_string();
    let (artist_name, album_artist) = (name(artist), name(by));
    Some(Track {
        id: own,
        title: found.name().to_string(),
        album: album.name().to_string(),
        length_ms: i64::from(found.duration()),
        number: i64::from(found.number()),
        disc: i64::from(found.disc_number()),
        year: i64::from(album.date.year()),
        album_artist: if album_artist == artist_name {
            String::new()
        } else {
            album_artist
        },
        cover: cover(album),
        album_id: id(album.gid()),
        artist_id: artist.map_or(String::new(), |artist| id(artist.gid())),
        artist: artist_name,
    })
}

/// Rich metadata, technical details, and artwork slots for a track (contract v1.4).
pub fn track_detail(
    found: &metadata::Track,
    quality_kbps: u32,
    favorite: Option<bool>,
    artist: Option<&metadata::Artist>,
) -> Option<TrackDetail> {
    let basic = track(found)?;
    let album = found.album.get_or_default();
    let contract_track = alpaca_sources::Track {
        id: basic.id.clone(),
        title: basic.title.clone(),
        artist: basic.artist.clone(),
        album: basic.album.clone(),
        length_ms: i32::try_from(basic.length_ms.max(0)).unwrap_or(i32::MAX),
        number: i32::try_from(basic.number.max(0)).unwrap_or(0),
        disc: i32::try_from(basic.disc.max(0)).unwrap_or(0),
        year: i32::try_from(basic.year.max(0)).unwrap_or(0),
        genre: String::new(),
        album_artist: basic.album_artist.clone(),
        rating: 0,
    };

    let mut tags = BTreeMap::new();
    let mut put = |k: &str, v: &str| {
        let v = v.trim();
        if !v.is_empty() {
            tags.insert(k.to_string(), v.to_string());
        }
    };
    put("title", &basic.title);
    put("artist", &basic.artist);
    put("album", &basic.album);
    put("albumartist", &basic.album_artist);
    if basic.year > 0 {
        put("year", &basic.year.to_string());
    }
    if basic.number > 0 {
        put("track", &basic.number.to_string());
    }
    if basic.disc > 0 {
        put("disc", &basic.disc.to_string());
    }
    if album.date.year() > 0 {
        let date = match (album.date.month(), album.date.day()) {
            (m @ 1..=12, d @ 1..=31) => format!("{:04}-{m:02}-{d:02}", album.date.year()),
            (m @ 1..=12, _) => format!("{:04}-{m:02}", album.date.year()),
            _ => album.date.year().to_string(),
        };
        put("date", &date);
    }
    put("label", album.label());
    if album.has_type() {
        let kind = match album.type_() {
            metadata::album::Type::ALBUM => "Album",
            metadata::album::Type::SINGLE => "Single",
            metadata::album::Type::COMPILATION => "Compilation",
            metadata::album::Type::EP => "EP",
            metadata::album::Type::AUDIOBOOK => "Audiobook",
            metadata::album::Type::PODCAST => "Podcast",
        };
        put("release_type", kind);
    }
    if let Some(isrc) = found
        .external_id
        .iter()
        .find(|ext| ext.type_().eq_ignore_ascii_case("isrc"))
    {
        put("isrc", isrc.id());
    }
    let copyrights: Vec<&str> = album
        .copyright
        .iter()
        .map(|c| c.text().trim())
        .filter(|text| !text.is_empty())
        .collect();
    if !copyrights.is_empty() {
        put("copyright", &copyrights.join(" / "));
    }
    let roles = |role: metadata::artist_with_role::ArtistRole| -> String {
        found
            .artist_with_role
            .iter()
            .filter(|a| a.role() == role)
            .map(|a| a.artist_name().trim())
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    };
    put("composer", &roles(metadata::artist_with_role::ArtistRole::ARTIST_ROLE_COMPOSER));
    put("conductor", &roles(metadata::artist_with_role::ArtistRole::ARTIST_ROLE_CONDUCTOR));
    put("remixer", &roles(metadata::artist_with_role::ArtistRole::ARTIST_ROLE_REMIXER));
    if found.explicit() {
        put("explicit", "true");
    }
    put("uri", &format!("{TRACK}{}", basic.id));

    let mut artworks = Vec::new();
    if let Some((hex, width, height)) = cover_image(album) {
        artworks.push(ArtworkRef {
            id: format!("image:{hex}"),
            role: ArtworkRole::FrontCover,
            mime: "image/jpeg".into(),
            width,
            height,
            ..ArtworkRef::default()
        });
    }
    if let Some((hex, width, height)) = artist.and_then(portrait_image) {
        artworks.push(ArtworkRef {
            id: format!("image:{hex}"),
            role: ArtworkRole::Artist,
            mime: "image/jpeg".into(),
            width,
            height,
            ..ArtworkRef::default()
        });
    }

    let technical = TechnicalInfo {
        codec: "vorbis".into(),
        container: "ogg".into(),
        bitrate_kbps: quality_kbps,
        sample_rate: SAMPLE_RATE,
        channels: 2,
        length_ms: contract_track.length_ms,
        ..TechnicalInfo::default()
    };

    Some(TrackDetail {
        track: contract_track,
        tags,
        technical,
        lyrics: None,
        artworks,
        stats: TrackStats {
            play_count: 0,
            rating: 0,
            favorite,
        },
        capabilities: EditCapabilities::default(),
    })
}

/// The addresses of an album's tracks, in the order of its discs and of each disc.
pub fn album_tracks(album: &metadata::Album) -> Vec<String> {
    let tracks = album.disc.iter().flat_map(|disc| &disc.track);
    let ids = tracks.map(|track| id(track.gid()));
    ids.filter(|id| !id.is_empty())
        .map(|id| format!("{TRACK}{id}"))
        .collect()
}

/// What an album's address starts with.
pub const ALBUM: &str = "spotify:album:";
/// What an artist's address starts with.
pub const ARTIST: &str = "spotify:artist:";

/// The addresses of the albums an artist has, each once: the albums in the service's
/// order, then the singles. Of the several releases of one album it is the first.
pub fn artist_albums(artist: &metadata::Artist) -> Vec<String> {
    let groups = artist.album_group.iter().chain(&artist.single_group);
    let firsts = groups.filter_map(|group| group.album.first());
    let mut once = std::collections::HashSet::new();
    let ids = firsts.map(|album| id(album.gid()));
    ids.filter(|id| !id.is_empty() && once.insert(id.clone()))
        .map(|id| format!("{ALBUM}{id}"))
        .collect()
}

/// The album at `uri` as a group whose tracks Alpaca asks for; `None` for one with no
/// name. Its detail is who it is by: its first artist, or with none said `by`.
pub fn album(uri: &str, found: &metadata::Album, by: &str) -> Option<Group> {
    let id = uri.strip_prefix(ALBUM)?;
    if found.name().is_empty() {
        return None;
    }
    let named = found.artist.first().map_or("", |artist| artist.name());
    Some(Group {
        id: format!("album:{id}"),
        name: found.name().to_string(),
        detail: if named.is_empty() { by } else { named }.to_string(),
        kind: "album",
    })
}

/// The tracks a page names, in its order with repeats kept, and the pages to read after
/// it. Anything on it that is not a track is passed over. A page with no tracks that
/// says where it is itself is read from there.
pub fn page(page: &ContextPage) -> (Vec<String>, Vec<String>) {
    let tracks: Vec<String> = page
        .tracks
        .iter()
        .map(|track| track.uri())
        .filter(|uri| is_track(uri))
        .map(str::to_string)
        .collect();
    let own = tracks.is_empty().then(|| page.page_url());
    let further = own.into_iter().chain([page.next_page_url()]);
    let further = further.filter(|url| !url.is_empty()).map(str::to_string);
    (tracks, further.collect())
}

/// The pages a context came with.
pub fn pages(context: &Context) -> &[ContextPage] {
    &context.pages
}

/// Where the tracks of a context come from that names none itself: a list the service
/// makes up as it is asked, and goes on making up page after page, says so in what it
/// says of itself. `None` for a context with tracks, or with pages to read.
pub fn made_up(context: &Context) -> Option<&str> {
    let empty = |page: &ContextPage| {
        page.tracks.is_empty() && page.page_url().is_empty() && page.next_page_url().is_empty()
    };
    let url = context.metadata.get(MADE_UP_AT)?;
    (context.pages.iter().all(empty) && !url.is_empty()).then_some(url.as_str())
}

/// Whether `uri` is a track's address: `spotify:track:` and an id of letters and digits.
pub fn is_track(uri: &str) -> bool {
    uri.strip_prefix(TRACK)
        .is_some_and(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// The listener's playlists from their rootlist, in its order. A folder's markers are
/// passed over, and so is a list with no name. The detail says how many tracks, and who
/// made it when that is not `me`.
pub fn playlists(list: &SelectedListContent, me: &str) -> Vec<Group> {
    let contents = list.contents.get_or_default();
    // an item and what is said of it are paired by their place
    let paired = contents.items.iter().zip(&contents.meta_items);
    let lists = paired.filter_map(|(item, meta)| {
        let id = item.uri().strip_prefix(PLAYLIST)?;
        let name = meta.attributes.name();
        if id.is_empty() || name.is_empty() {
            return None;
        }
        let owner = Some(meta.owner_username())
            .filter(|owner| !owner.is_empty() && !owner.eq_ignore_ascii_case(me));
        let detail = match (meta.length(), owner) {
            (1.., Some(owner)) => format!("{} tracks, by {owner}", meta.length()),
            (1.., None) => format!("{} tracks", meta.length()),
            (_, Some(owner)) => format!("by {owner}"),
            (_, None) => String::new(),
        };
        Some(Group {
            id: format!("playlist:{id}"),
            name: name.to_string(),
            detail,
            kind: "playlist",
        })
    });
    lists.collect()
}

/// The albums and the artists of `tracks`, for a search: each once, the ones with the
/// most tracks among those found first, and of as many the one found first. An album's
/// detail is who it is by.
pub fn groups(tracks: &[Track]) -> Vec<Group> {
    let mut found: Vec<(Group, usize)> = Vec::new();
    let mut count = |group: Group| match found.iter_mut().find(|(known, _)| known.id == group.id) {
        Some((_, times)) => *times += 1,
        None => found.push((group, 1)),
    };
    for track in tracks {
        if !track.artist_id.is_empty() && !track.artist.is_empty() {
            count(Group {
                id: format!("artist:{}", track.artist_id),
                name: track.artist.clone(),
                detail: String::new(),
                kind: "artist",
            });
        }
        if !track.album_id.is_empty() && !track.album.is_empty() {
            let by = Some(&track.album_artist).filter(|by| !by.is_empty());
            count(Group {
                id: format!("album:{}", track.album_id),
                name: track.album.clone(),
                detail: by.unwrap_or(&track.artist).clone(),
                kind: "album",
            });
        }
    }
    // a stable sort: among as many, the order they were found in stays
    found.sort_by_key(|(_, times)| std::cmp::Reverse(*times));
    found.into_iter().map(|(group, _)| group).collect()
}

/// The service's address of the group Alpaca asks the tracks of: `playlist:`, `album:`
/// or `artist:` and an id of letters and digits. `None` for anything else.
pub fn group_uri(group: &str) -> Option<String> {
    let (kind, id) = group.split_once(':')?;
    let known = matches!(kind, "playlist" | "album" | "artist");
    let plain = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric());
    (known && plain).then(|| format!("spotify:{kind}:{id}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recorded<M: protobuf::MessageFull>(name: &str) -> M {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/recorded")
            .join(name);
        let text = std::fs::read_to_string(file).unwrap();
        protobuf_json_mapping::parse_from_str::<M>(&text).unwrap()
    }

    #[test]
    fn a_recorded_track_is_read_with_its_album_its_year_and_its_widest_cover() {
        let read = track(&recorded::<metadata::Track>("track.json")).unwrap();
        assert_eq!(read.id, "15tdjaSaSNFxjrKtj52kDZ");
        assert_eq!(
            (
                read.title.as_str(),
                read.artist.as_str(),
                read.album.as_str()
            ),
            ("Crestfallen", "Imminence", "Crestfallen")
        );
        assert_eq!(
            (read.length_ms, read.number, read.disc, read.year),
            (244_064, 1, 1, 2026)
        );
        // the album is by the track's artist: not said twice
        assert_eq!(read.album_artist, "");
        // the picture of 640 wide, of the three
        assert_eq!(read.cover, "ab67616d0000b273e3f8fa5eebf3179532c29c78");
        assert_eq!(read.album_id.len(), 22);
        assert_eq!(read.artist_id.len(), 22);
    }

    #[test]
    fn a_track_with_little_said_of_it_is_still_a_track() {
        let mut bare = metadata::Track::new();
        assert_eq!(track(&bare), None);
        bare.set_gid(vec![7; 16]);
        bare.set_name("Bare".into());
        let read = track(&bare).unwrap();
        assert_eq!(read.id.len(), 22);
        assert_eq!((read.title.as_str(), read.cover.as_str()), ("Bare", ""));
        // on a compilation the album is by somebody else, which is said
        let mut by = metadata::Artist::new();
        by.set_name("Various Artists".into());
        let mut singer = metadata::Artist::new();
        singer.set_name("A Singer".into());
        bare.album.mut_or_insert_default().artist.push(by);
        bare.artist.push(singer);
        let read = track(&bare).unwrap();
        assert_eq!(
            (read.artist.as_str(), read.album_artist.as_str()),
            ("A Singer", "Various Artists")
        );
    }

    #[test]
    fn an_albums_tracks_come_in_the_order_of_its_discs() {
        let mut album = metadata::Album::new();
        for disc in [[1u8, 2], [3, 4]] {
            let mut on = metadata::Disc::new();
            for byte in disc {
                let mut track = metadata::Track::new();
                track.set_gid(vec![byte; 16]);
                on.track.push(track);
            }
            // a track with no id is passed over
            on.track.push(metadata::Track::new());
            album.disc.push(on);
        }
        let tracks = album_tracks(&album);
        let expected: Vec<String> = [1u8, 2, 3, 4]
            .iter()
            .map(|byte| format!("{TRACK}{}", id(&[*byte; 16])))
            .collect();
        assert_eq!(tracks, expected);
        assert_eq!(album_tracks(&metadata::Album::new()), Vec::<String>::new());
    }

    fn page_of(json: &str) -> ContextPage {
        protobuf_json_mapping::parse_from_str::<ContextPage>(json).unwrap()
    }

    #[test]
    fn a_page_names_its_tracks_in_order_and_where_to_read_on() {
        let read = page(&page_of(
            r#"{"pageUrl": "hm://here", "nextPageUrl": "hm://next", "tracks": [
                {"uri": "spotify:track:b"}, {"uri": "spotify:episode:e"},
                {"uri": "spotify:track:a"}, {"uri": "spotify:track:b"}, {"uri": "spotify:track:"}]}"#,
        ));
        assert_eq!(
            read.0,
            ["spotify:track:b", "spotify:track:a", "spotify:track:b"]
        );
        assert_eq!(read.1, ["hm://next"]);
        // a page that only says where it is, is read from there, then on
        let empty = page(&page_of(
            r#"{"pageUrl": "hm://here", "nextPageUrl": "hm://next"}"#,
        ));
        assert_eq!(empty.0, Vec::<String>::new());
        assert_eq!(empty.1, ["hm://here", "hm://next"]);
        assert_eq!(page(&page_of("{}")), (vec![], vec![]));
    }

    #[test]
    fn the_recorded_rootlist_gives_its_playlists_without_the_folder() {
        let list = recorded::<SelectedListContent>("rootlist.json");
        let read = playlists(&list, "Listener");
        assert_eq!(
            read,
            [
                Group {
                    id: "playlist:0examplePlaylist000001".into(),
                    name: "Driving".into(),
                    detail: "151 tracks".into(),
                    kind: "playlist",
                },
                Group {
                    id: "playlist:37i9dQZF1EYkqdzj48dyYq".into(),
                    name: "DJ".into(),
                    detail: "by spotify".into(),
                    kind: "playlist",
                },
            ]
        );
        assert_eq!(
            group_uri(&read[0].id).as_deref(),
            Some("spotify:playlist:0examplePlaylist000001")
        );
        for other in ["playlist:", "user:somebody", "album:a/b", "nothing", ""] {
            assert_eq!(group_uri(other), None, "{other}");
        }
    }

    #[test]
    fn a_searchs_tracks_give_their_albums_and_artists_the_most_found_first() {
        let song = |artist: &str, album: &str, by: &str| Track {
            artist: artist.into(),
            artist_id: format!("id{artist}"),
            album: album.into(),
            album_id: format!("id{album}"),
            album_artist: by.into(),
            ..Track::default()
        };
        let found = [
            song("One", "First", ""),
            song("Two", "Second", "Various"),
            song("Two", "Third", ""),
        ];
        let names: Vec<(String, String, &str)> = groups(&found)
            .into_iter()
            .map(|group| (group.name, group.detail, group.kind))
            .collect();
        assert_eq!(
            names,
            [
                ("Two".to_string(), String::new(), "artist"),
                ("One".to_string(), String::new(), "artist"),
                ("First".to_string(), "One".to_string(), "album"),
                ("Second".to_string(), "Various".to_string(), "album"),
                ("Third".to_string(), "Two".to_string(), "album"),
            ]
        );
    }

    #[test]
    fn a_recorded_track_detail_carries_tags_technical_and_artworks() {
        let mut artist = metadata::Artist::new();
        let mut portrait = metadata::Image::new();
        portrait.set_file_id(vec![0xab; 20]);
        portrait.set_width(640);
        portrait.set_height(640);
        artist.portrait_group.mut_or_insert_default().image.push(portrait);

        let detail = track_detail(
            &recorded::<metadata::Track>("track.json"),
            320,
            Some(true),
            Some(&artist),
        )
        .unwrap();
        assert_eq!(detail.track.id, "15tdjaSaSNFxjrKtj52kDZ");
        assert_eq!(detail.track.title, "Crestfallen");
        assert_eq!(detail.tags.get("label").map(String::as_str), Some("Sumerian Records"));
        assert_eq!(detail.tags.get("date").map(String::as_str), Some("2026-07-22"));
        assert_eq!(detail.tags.get("release_type").map(String::as_str), Some("Single"));
        assert_eq!(
            detail.tags.get("uri").map(String::as_str),
            Some("spotify:track:15tdjaSaSNFxjrKtj52kDZ")
        );
        assert_eq!(detail.technical.codec, "vorbis");
        assert_eq!(detail.technical.container, "ogg");
        assert_eq!(detail.technical.bitrate_kbps, 320);
        assert_eq!(detail.technical.sample_rate, SAMPLE_RATE);
        assert_eq!(detail.technical.channels, 2);
        assert_eq!(detail.technical.length_ms, 244_064);
        assert_eq!(detail.stats.favorite, Some(true));
        assert_eq!(detail.artworks.len(), 2);
        assert_eq!(detail.artworks[0].role, ArtworkRole::FrontCover);
        assert_eq!(
            detail.artworks[0].id,
            "image:ab67616d0000b273e3f8fa5eebf3179532c29c78"
        );
        assert_eq!((detail.artworks[0].width, detail.artworks[0].height), (640, 640));
        assert_eq!(detail.artworks[1].role, ArtworkRole::Artist);
        assert_eq!(detail.artworks[1].id, format!("image:{}", "ab".repeat(20)));
    }
}
