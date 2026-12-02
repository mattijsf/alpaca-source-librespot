// SPDX-License-Identifier: GPL-3.0-or-later

//! What this source asks of the streaming service ([`Service`]), and the one that asks
//! it for real over a librespot session ([`Live`]). The library is worked out against
//! the trait, so the tests answer from recorded answers and need no account.
//!
//! The source keeps one session: it is opened when the first question needs it, with the
//! credential the sign-in kept, and opened again once the service drops it.

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use librespot_core::authentication::Credentials;
use librespot_core::cache::Cache;
use librespot_core::config::SessionConfig;
use librespot_core::error::ErrorKind;
use librespot_core::session::Session;
use librespot_protocol::context::Context;
use librespot_protocol::context_page::ContextPage;
use librespot_protocol::extended_metadata::{BatchedEntityRequest, EntityRequest, ExtensionQuery};
use librespot_protocol::extension_kind::ExtensionKind;
use librespot_protocol::metadata;
use librespot_protocol::playlist4_external::SelectedListContent;
use protobuf::{EnumOrUnknown, Message};

use crate::collection2v2::{DeltaRequest, DeltaResponse, PageRequest, PageResponse};
use protobuf_json_mapping::ParseOptions;
use tokio::runtime::Runtime;

use crate::store::Store;

/// The service's client id for its desktop program. The sign-in, the session and the
/// credential all have to be under the same id.
pub const CLIENT_ID: &str = "65b708073fc0480ea92a077233ca87bd";
/// The folder of the store the credential is kept in, and the credential's file there.
pub const ACCOUNT: &str = "account";
pub const CREDENTIAL: &str = "account/credentials.json";
/// Where the id this computer has at the service is kept.
const DEVICE: &str = "device.txt";

/// How long a connect may take: only its first step has a limit of librespot's.
const CONNECT_PATIENCE: Duration = Duration::from_secs(20);
/// How long one question may take: librespot tries a failed one up to ten times.
const QUESTION_PATIENCE: Duration = Duration::from_secs(15);
/// How long the account's kind is waited for after a connect.
const KIND_PATIENCE: Duration = Duration::from_secs(5);
/// How many of the listener's playlists are asked for at once, and how often at most.
const ROOTLIST_PAGE: usize = 120;
const ROOTLIST_PAGES: usize = 50;
/// How much of what the listener saved is asked for at once, and how often at most.
const SAVED_PAGE: i32 = 300;
const SAVED_PAGES: usize = 400;
/// The sets of the listener's collection: the one that holds liked songs and saved
/// albums and the one that holds the artists they follow; where a set is asked for, and
/// the kind of its messages.
pub const SAVED_SET: &str = "collection";
pub const ARTISTS_SET: &str = "artist";
const SAVED_AT: &str = "/collection/v2/paging";
const CHANGED_AT: &str = "/collection/v2/delta";
const SAVED_KIND: &str = "application/vnd.collection-v2.spotify.proto";

/// What to tell a listener who is not signed in.
pub const SIGN_IN: &str = "nobody is signed in: sign in under Preferences > Sources";

/// What is asked of the service.
pub trait Service {
    /// Who is signed in, as the service knows them.
    fn user(&self) -> Result<String, String>;
    /// What `uri` holds: an album, a playlist, the listener's liked songs, a search.
    fn context(&self, uri: &str) -> Result<Context, String>;
    /// The page of a context at `url`.
    fn page(&self, url: &str) -> Result<ContextPage, String>;
    /// The context at `url`: one the service makes up when it is asked, which a list
    /// names where it holds no tracks itself ([`crate::read::made_up`]).
    fn made_up(&self, url: &str) -> Result<Context, String>;
    /// What is known of the tracks at `uris`: for each one the service answers for, the
    /// address it answers under and the track. It may leave some out.
    fn tracks(&self, uris: &[String]) -> Result<Vec<(String, metadata::Track)>, String>;
    /// What is known of the albums at `uris`, likewise.
    fn albums(&self, uris: &[String]) -> Result<Vec<(String, metadata::Album)>, String>;
    /// What is known of the artists at `uris`, likewise: each with the albums it has.
    fn artists(&self, uris: &[String]) -> Result<Vec<(String, metadata::Artist)>, String>;
    /// The listener's playlists and folders, all of them.
    fn rootlist(&self) -> Result<SelectedListContent, String>;
    /// All the listener has in the set `set` of their collection: liked songs and
    /// whole albums in [`SAVED_SET`], the artists they follow in [`ARTISTS_SET`].
    fn saved(&self, set: &str) -> Result<Saved, String>;
    /// Whether the set `set` is as it was when the service gave `mark`: the mark to
    /// keep from now on when it is, `None` when it changed or the service cannot tell
    /// from that mark.
    fn unchanged(&self, set: &str, mark: &str) -> Result<Option<String>, String>;
}

/// What a set of the listener's collection holds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Saved {
    /// The addresses: of tracks and albums, or of artists.
    pub uris: Vec<String>,
    /// The service's mark of the moment they were read, to ask later whether anything
    /// changed since.
    pub mark: String,
}

/// The service over a librespot session.
pub struct Live {
    runtime: Arc<Runtime>,
    session: Session,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.session.shutdown();
    }
}

/// The runtime librespot's sessions run on.
pub fn runtime() -> Result<Runtime, String> {
    let made = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build();
    made.map_err(|e| format!("could not start: {e}"))
}

/// The session's settings: the desktop client id, and one id for this computer on every
/// run, so the account does not see a new device each time.
pub fn config(store: &Store) -> SessionConfig {
    let mut config = SessionConfig {
        client_id: CLIENT_ID.to_string(),
        ..SessionConfig::default()
    };
    let kept = store.read(DEVICE).map(|id| id.trim().to_string());
    match kept.filter(|id| !id.is_empty()) {
        Some(id) => config.device_id = id,
        None => {
            let _ = store.keep(DEVICE, config.device_id.as_bytes());
        }
    }
    config
}

/// librespot's way to read and to keep the credential. It makes the folder the
/// credential is kept in when that is not there.
pub fn cache(store: &Store) -> Result<Cache, String> {
    Cache::new(Some(store.file(ACCOUNT)), None, None, None)
        .map_err(|e| format!("could not read who is signed in: {e}"))
}

/// The credential the sign-in kept; `None` when nobody is signed in.
pub fn credential(store: &Store) -> Option<Credentials> {
    if !store.file(CREDENTIAL).is_file() {
        return None;
    }
    cache(store).ok()?.credentials()
}

/// The account's kind once the service said it: `premium`, or another that cannot play.
/// `None` when it did not say in time.
pub async fn kind(session: &Session) -> Option<String> {
    let until = Instant::now() + KIND_PATIENCE;
    loop {
        match session.get_user_attribute("type") {
            Some(kind) => return Some(kind),
            None if session.is_invalid() || Instant::now() >= until => return None,
            None => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    }
}

/// Opens a session with `credentials` on a runtime that is entered.
///
/// # Errors
/// Says why it could not connect. A credential the service refuses is `Err(None)`.
pub async fn connect(
    config: SessionConfig,
    cache: Cache,
    credentials: Credentials,
    keep: bool,
) -> Result<Session, Option<String>> {
    let session = Session::new(config, Some(cache));
    let connecting = session.connect(credentials, keep);
    match tokio::time::timeout(CONNECT_PATIENCE, connecting).await {
        Ok(Ok(())) => Ok(session),
        Ok(Err(why)) => {
            session.shutdown();
            if why.kind == ErrorKind::PermissionDenied {
                return Err(None);
            }
            Err(Some(format!("could not connect to the service: {why}")))
        }
        Err(_) => {
            session.shutdown();
            Err(Some("could not connect to the service in time".into()))
        }
    }
}

impl Live {
    /// A session for whoever is signed in, on `runtime`.
    ///
    /// # Errors
    /// Says so when nobody is signed in or the service could not be reached. A sign-in
    /// the service no longer accepts is forgotten, so the listener is asked to sign in.
    pub fn open(store: &Store, runtime: &Arc<Runtime>) -> Result<Live, String> {
        let credentials = credential(store).ok_or(SIGN_IN)?;
        let cache = cache(store)?;
        let connecting = connect(config(store), cache, credentials, false);
        match runtime.block_on(connecting) {
            Ok(session) => Ok(Live {
                runtime: Arc::clone(runtime),
                session,
            }),
            Err(Some(why)) => Err(why),
            Err(None) => {
                store.forget(CREDENTIAL);
                Err(
                    "the service no longer accepts this sign-in: sign in again under \
                     Preferences > Sources"
                        .into(),
                )
            }
        }
    }

    /// The session, for the player.
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The runtime the session is on.
    pub fn runtime(&self) -> &Runtime {
        &self.runtime
    }

    /// The answer to one question, or that it took too long.
    fn ask<T, E: std::fmt::Display>(
        &self,
        question: impl Future<Output = Result<T, E>>,
    ) -> Result<T, String> {
        let answered = self
            .runtime
            .block_on(async { tokio::time::timeout(QUESTION_PATIENCE, question).await });
        match answered {
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(why)) => Err(format!("the service did not answer: {why}")),
            Err(_) => Err("the service did not answer in time".into()),
        }
    }

    /// The answer to a question about the listener's collection, put to `at` as `body`.
    fn collection(&self, at: &str, body: &[u8]) -> Result<Vec<u8>, String> {
        let kind = http::HeaderValue::from_static(SAVED_KIND);
        let mut headers = http::HeaderMap::new();
        headers.insert(http::header::CONTENT_TYPE, kind.clone());
        headers.insert(http::header::ACCEPT, kind);
        let spclient = self.session.spclient();
        let asking = spclient.request(&http::Method::POST, at, Some(headers), Some(body));
        Ok(self.ask(asking)?.to_vec())
    }

    /// What is known of the things of `kind` at `uris`: for each one the service answers
    /// for, the address it answers under and what it says.
    fn metadata<M: Message>(
        &self,
        kind: ExtensionKind,
        uris: &[String],
    ) -> Result<Vec<(String, M)>, String> {
        let asked = |uri: &String| EntityRequest {
            entity_uri: uri.clone(),
            query: vec![ExtensionQuery {
                extension_kind: EnumOrUnknown::new(kind),
                ..ExtensionQuery::default()
            }],
            ..EntityRequest::default()
        };
        let request = BatchedEntityRequest {
            entity_request: uris.iter().map(asked).collect(),
            ..BatchedEntityRequest::default()
        };
        let batch = self.ask(self.session.spclient().get_extended_metadata(request))?;
        let mut answered = Vec::new();
        for entity in batch.extended_metadata {
            for data in entity.extension_data {
                let held = data.extension_data.into_option();
                let found = held.and_then(|held| M::parse_from_bytes(&held.value).ok());
                answered.extend(found.map(|found| (data.entity_uri, found)));
            }
        }
        Ok(answered)
    }
}

impl Service for Live {
    fn user(&self) -> Result<String, String> {
        Ok(self.session.username())
    }

    fn context(&self, uri: &str) -> Result<Context, String> {
        self.ask(self.session.spclient().get_context(uri))
    }

    fn made_up(&self, url: &str) -> Result<Context, String> {
        let bytes = self.ask(self.session.spclient().get_next_page(url))?;
        let json = std::str::from_utf8(&bytes).map_err(|_| "the service's list is not text")?;
        let options = ParseOptions {
            ignore_unknown_fields: true,
            ..ParseOptions::default()
        };
        protobuf_json_mapping::parse_from_str_with_options::<Context>(json, &options)
            .map_err(|e| format!("the service's list could not be read: {e}"))
    }

    fn page(&self, url: &str) -> Result<ContextPage, String> {
        let bytes = self.ask(self.session.spclient().get_next_page(url))?;
        let json = std::str::from_utf8(&bytes).map_err(|_| "the service's page is not text")?;
        // a part this build has no name for is passed over, so the tracks beside it stay
        let options = ParseOptions {
            ignore_unknown_fields: true,
            ..ParseOptions::default()
        };
        protobuf_json_mapping::parse_from_str_with_options::<ContextPage>(json, &options)
            .map_err(|e| format!("the service's page could not be read: {e}"))
    }

    fn tracks(&self, uris: &[String]) -> Result<Vec<(String, metadata::Track)>, String> {
        self.metadata(ExtensionKind::TRACK_V4, uris)
    }

    fn albums(&self, uris: &[String]) -> Result<Vec<(String, metadata::Album)>, String> {
        self.metadata(ExtensionKind::ALBUM_V4, uris)
    }

    fn artists(&self, uris: &[String]) -> Result<Vec<(String, metadata::Artist)>, String> {
        self.metadata(ExtensionKind::ARTIST_V4, uris)
    }

    fn saved(&self, set: &str) -> Result<Saved, String> {
        let (mut saved, mut token) = (Saved::default(), String::new());
        for page in 0..SAVED_PAGES {
            let asked = PageRequest {
                username: self.session.username(),
                set: set.to_string(),
                pagination_token: token,
                limit: SAVED_PAGE,
                ..PageRequest::default()
            };
            let body = asked
                .write_to_bytes()
                .map_err(|e| format!("could not ask for what is saved: {e}"))?;
            let got = PageResponse::parse_from_bytes(&self.collection(SAVED_AT, &body)?)
                .map_err(|e| format!("what is saved could not be read: {e}"))?;
            // the mark of the first page: what changes while the rest is read counts as
            // changed since
            if page == 0 {
                saved.mark = got.sync_token;
            }
            let there = got.items.into_iter().filter(|item| !item.is_removed);
            saved.uris.extend(there.map(|item| item.uri));
            token = got.next_page_token;
            if token.is_empty() {
                break;
            }
        }
        Ok(saved)
    }

    fn unchanged(&self, set: &str, mark: &str) -> Result<Option<String>, String> {
        let asked = DeltaRequest {
            username: self.session.username(),
            set: set.to_string(),
            last_sync_token: mark.to_string(),
            ..DeltaRequest::default()
        };
        let body = asked
            .write_to_bytes()
            .map_err(|e| format!("could not ask what changed: {e}"))?;
        let got = DeltaResponse::parse_from_bytes(&self.collection(CHANGED_AT, &body)?)
            .map_err(|e| format!("what changed could not be read: {e}"))?;
        let same = got.delta_update_possible && got.items.is_empty();
        Ok(same.then_some(got.sync_token))
    }

    fn rootlist(&self) -> Result<SelectedListContent, String> {
        let mut whole: Option<SelectedListContent> = None;
        let mut from = 0;
        for _ in 0..ROOTLIST_PAGES {
            let asking = self
                .session
                .spclient()
                .get_rootlist(from, Some(ROOTLIST_PAGE));
            let bytes = self.ask(asking)?;
            let mut page = SelectedListContent::parse_from_bytes(&bytes)
                .map_err(|e| format!("the service's playlists could not be read: {e}"))?;
            let got = page.contents.items.len();
            let more = page.contents.truncated() && got > 0;
            match whole.as_mut() {
                None => whole = Some(page),
                // joined, so a list and what is said of it stay at the same place
                Some(all) => {
                    let taken = page.contents.mut_or_insert_default();
                    let items = std::mem::take(&mut taken.items);
                    let names = std::mem::take(&mut taken.meta_items);
                    let joined = all.contents.mut_or_insert_default();
                    joined.items.extend(items);
                    joined.meta_items.extend(names);
                }
            }
            from += got;
            if !more {
                break;
            }
        }
        Ok(whole.unwrap_or_default())
    }
}
