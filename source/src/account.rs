// SPDX-License-Identifier: GPL-3.0-or-later

//! The listener's account at the service: who is signed in, signing in and signing out.
//!
//! A sign-in happens on the service's own page in the listener's browser. This program
//! never sees a password: the page sends the browser back to this computer with a code,
//! which is exchanged for a token, which a first session turns into a credential that
//! later sessions sign in with. The credential is kept in the store, for the listener
//! alone, and nothing of it is ever written out or said.
//!
//! Where no port on this computer can be listened on for the browser's way back, the
//! sign-in is by a code the listener types on the service's page instead.
//!
//! While a sign-in runs, Alpaca is told what page to open and what to tell the listener
//! ([`Step`]), and it gives up when Alpaca says the listener did.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use alpaca_sources::Step;

use librespot_core::authentication::Credentials;
use librespot_oauth::DeviceAuthClientBuilder;
use oauth2::basic::BasicClient;
use oauth2::url::Url;
use oauth2::{
    AuthUrl, AuthorizationCode, ClientId, CsrfToken, PkceCodeChallenge, RedirectUrl, Scope,
    TokenResponse, TokenUrl,
};
use tokio::runtime::Runtime;

use crate::service::{self, ACCOUNT, CLIENT_ID, CREDENTIAL};
use crate::store::Store;

/// The service's pages a sign-in goes through.
const AUTHORIZE: &str = "https://accounts.spotify.com/authorize";
const TOKEN: &str = "https://accounts.spotify.com/api/token";
/// The ports on this computer the browser may be sent back to, in the order they are
/// tried, and the path there.
const PORTS: [u16; 2] = [5588, 8898];
const BACK: &str = "/login";
/// What the sign-in asks of the account: to read the library and to play. One the
/// service does not know fails the whole request, so the list is the one in use on
/// Android.
const SCOPES: [&str; 11] = [
    "app-remote-control",
    "playlist-read",
    "playlist-read-collaborative",
    "playlist-read-private",
    "streaming",
    "user-follow-read",
    "user-library-read",
    "user-modify-playback-state",
    "user-read-currently-playing",
    "user-read-playback-state",
    "user-read-private",
];
/// How long the listener has to sign in on the page.
const PATIENCE: Duration = Duration::from_secs(5 * 60);
/// How long one step with the service may take.
const STEP_PATIENCE: Duration = Duration::from_secs(20);
/// How often a wait looks whether the sign-in was given up.
const LOOKED_EVERY: Duration = Duration::from_millis(50);
/// What a sign-in that was given up says.
const STOPPED: &str = "the sign-in was stopped";

/// What the browser shows once it is back.
const DONE: &str = "<!doctype html><meta charset=\"utf-8\"><title>Alpaca</title>\
    <body style=\"font: 16px system-ui; margin: 3em auto; max-width: 26em\">\
    <h1>Signed in</h1><p>This page can be closed. Alpaca lists your music now.</p>";
const REFUSED: &str = "<!doctype html><meta charset=\"utf-8\"><title>Alpaca</title>\
    <body style=\"font: 16px system-ui; margin: 3em auto; max-width: 26em\">\
    <h1>Not signed in</h1><p>This page can be closed. Sign in again from Alpaca's \
    Preferences.</p>";

/// Who is signed in, as the credential names them; `None` when nobody is.
pub fn who(store: &Store) -> Option<String> {
    let credentials = service::credential(store)?;
    Some(credentials.username.unwrap_or_default())
}

/// Forgets who was signed in and all that was fetched for them.
pub fn sign_out(store: &Store) {
    store.forget(ACCOUNT);
    store.forget(crate::library::FOLDER);
}

/// What a request from the browser says of the sign-in.
#[derive(Debug, PartialEq, Eq)]
enum Back {
    /// The code to exchange.
    Code(String),
    /// The listener, or the service, said no.
    Refused,
    /// Something else asked: a browser looking for an icon, another program.
    Other,
}

/// What the first line of a request says, for a sign-in that was started with `state`.
/// A code is taken only with the same state, so only the page this run opened counts.
fn back(request: &str, state: &str) -> Back {
    let path = request.split_whitespace().nth(1).unwrap_or("");
    let Ok(url) = Url::parse(&format!("http://127.0.0.1{path}")) else {
        return Back::Other;
    };
    if url.path() != BACK {
        return Back::Other;
    }
    let part = |name: &str| {
        let found = url.query_pairs().find(|(key, _)| key == name);
        found.map(|(_, value)| value.into_owned())
    };
    match (part("code"), part("state"), part("error")) {
        (Some(code), Some(said), None) if said == state && !code.is_empty() => Back::Code(code),
        (_, _, Some(_)) => Back::Refused,
        _ => Back::Other,
    }
}

/// Answers the browser with `page`.
fn answer(mut browser: &TcpStream, status: &str, page: &str) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n",
        page.len()
    );
    let _ = browser.write_all(head.as_bytes());
    let _ = browser.write_all(page.as_bytes());
    let _ = browser.flush();
}

/// Waits on `listener` for the browser to come back with the code of the sign-in that
/// was started with `state`, for `patience` at most and until `stop` is set. Other
/// requests are answered and passed over.
fn code(
    listener: &TcpListener,
    state: &str,
    patience: Duration,
    stop: &AtomicBool,
) -> Result<String, String> {
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("could not wait for the browser: {e}"))?;
    let until = Instant::now() + patience;
    while Instant::now() < until {
        if stop.load(Ordering::Relaxed) {
            return Err(STOPPED.into());
        }
        let Ok((browser, _)) = listener.accept() else {
            std::thread::sleep(LOOKED_EVERY);
            continue;
        };
        let _ = browser.set_nonblocking(false);
        let _ = browser.set_read_timeout(Some(Duration::from_secs(2)));
        let mut request = String::new();
        let _ = BufReader::new(&browser).read_line(&mut request);
        match back(&request, state) {
            Back::Code(code) => {
                answer(&browser, "200 OK", DONE);
                return Ok(code);
            }
            Back::Refused => {
                answer(&browser, "200 OK", REFUSED);
                return Err("the sign-in was not allowed on the service's page".into());
            }
            Back::Other => answer(&browser, "404 Not Found", ""),
        }
    }
    Err("nobody signed in on the page within five minutes".into())
}

/// What turns the code the browser came back with into a token.
type Exchange = Box<dyn FnOnce(&Runtime, String) -> Result<String, String>>;

/// A sign-in in the browser, with the way back to this computer at `port`: the page to
/// open, the state it was started with, and the exchange of its code.
struct Browser {
    page: String,
    state: String,
    exchange: Exchange,
}

fn browser(port: u16) -> Result<Browser, String> {
    let wrong = |e: oauth2::url::ParseError| format!("could not start the sign-in: {e}");
    let client = BasicClient::new(ClientId::new(CLIENT_ID.to_string()))
        .set_auth_uri(AuthUrl::new(AUTHORIZE.to_string()).map_err(wrong)?)
        .set_token_uri(TokenUrl::new(TOKEN.to_string()).map_err(wrong)?)
        .set_redirect_uri(
            RedirectUrl::new(format!("http://127.0.0.1:{port}{BACK}")).map_err(wrong)?,
        );
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let scopes = SCOPES.iter().map(|scope| Scope::new((*scope).to_string()));
    let (page, state) = client
        .authorize_url(CsrfToken::new_random)
        .add_scopes(scopes)
        .set_pkce_challenge(challenge)
        .url();
    let exchange = move |runtime: &Runtime, code: String| {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| format!("could not reach the service: {e}"))?;
        let asking = client
            .exchange_code(AuthorizationCode::new(code))
            .set_pkce_verifier(verifier)
            .request_async(&http);
        let answered =
            runtime.block_on(async { tokio::time::timeout(STEP_PATIENCE, asking).await });
        match answered {
            Ok(Ok(token)) => Ok(token.access_token().secret().clone()),
            Ok(Err(why)) => Err(format!("the service did not complete the sign-in: {why}")),
            Err(_) => Err("the service did not complete the sign-in in time".into()),
        }
    };
    Ok(Browser {
        page: page.to_string(),
        state: state.secret().clone(),
        exchange: Box::new(exchange),
    })
}

/// A token from a sign-in in the browser that comes back to this computer. `None` when
/// no port could be listened on.
fn by_browser(
    runtime: &Runtime,
    stop: &AtomicBool,
    told: &mut dyn FnMut(Step),
) -> Result<Option<String>, String> {
    let bound = PORTS.iter().find_map(|port| {
        let listener = TcpListener::bind(("127.0.0.1", *port)).ok()?;
        Some((listener, *port))
    });
    let Some((listener, port)) = bound else {
        return Ok(None);
    };
    let sign_in = browser(port)?;
    told(Step::Open(sign_in.page));
    told(Step::Say(
        "Waiting for you on the page that opened in the browser".into(),
    ));
    let code = code(&listener, &sign_in.state, PATIENCE, stop)?;
    told(Step::Say("Signing in…".into()));
    (sign_in.exchange)(runtime, code).map(Some)
}

/// A token from a sign-in by a code the listener types on the service's page.
fn by_code(
    runtime: &Runtime,
    stop: &AtomicBool,
    told: &mut dyn FnMut(Step),
) -> Result<String, String> {
    let wrong = |why: &dyn std::fmt::Display| format!("could not start the sign-in: {why}");
    let client = DeviceAuthClientBuilder::new(CLIENT_ID, SCOPES.to_vec())
        .build()
        .map_err(|e| wrong(&e))?;
    let asked = runtime.block_on(async {
        tokio::time::timeout(STEP_PATIENCE, client.request_device_code_async()).await
    });
    let pending = match asked {
        Ok(Ok(pending)) => pending,
        Ok(Err(why)) => return Err(wrong(&why)),
        Err(_) => return Err(wrong(&"the service did not answer in time")),
    };
    told(Step::Open(pending.url().to_string()));
    told(Step::Say(format!(
        "Type {} on the page that opened in the browser",
        pending.user_code()
    )));
    let mut polling = std::pin::pin!(client.poll_for_token_async(&pending));
    let polled = runtime.block_on(async {
        loop {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let waited = tokio::time::timeout(LOOKED_EVERY, polling.as_mut()).await;
            if let Ok(polled) = waited {
                return Some(polled);
            }
        }
    });
    let polled = polled.ok_or(STOPPED)?;
    let token = polled.map_err(|why| format!("the sign-in did not complete: {why}"))?;
    Ok(token.access_token)
}

/// Signs the listener in: tells Alpaca what page to open and what to say (`told`), waits
/// for the listener until `stop` is set, and keeps the credential the service gives.
/// With `typed` the sign-in is by a code typed on the service's page, also where the
/// browser could come back to this computer: for a listener whose browser is on another
/// device.
///
/// # Errors
/// Says why nobody was signed in, in words for the listener. An account that cannot
/// play is not kept.
pub fn sign_in(
    store: &Store,
    runtime: &Runtime,
    stop: &AtomicBool,
    told: &mut dyn FnMut(Step),
    typed: bool,
) -> Result<(), String> {
    let through_browser = if typed {
        None
    } else {
        by_browser(runtime, stop, told)?
    };
    let token = match through_browser {
        Some(token) => token,
        None => by_code(runtime, stop, told)?,
    };
    // the folder is made here, for the listener alone, before librespot writes into it
    store.make(ACCOUNT)?;
    let cache = service::cache(store)?;
    let config = service::config(store);
    let connected = runtime.block_on(async {
        let credentials = Credentials::with_access_token(token);
        let session = service::connect(config, cache, credentials, true).await?;
        let kind = service::kind(&session).await;
        session.shutdown();
        Ok::<_, Option<String>>(kind)
    });
    let kind = connected.map_err(|why| {
        why.unwrap_or_else(|| "the service did not accept the sign-in".to_string())
    })?;
    if let Some(kind) = kind.filter(|kind| kind != "premium") {
        sign_out(store);
        return Err(format!(
            "this account is {kind}, not Premium: the service plays here for Premium only"
        ));
    }
    store.restrict(CREDENTIAL);
    if who(store).is_none() {
        return Err("the sign-in could not be kept on this computer".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    #[test]
    fn only_the_way_back_of_this_sign_in_gives_a_code() {
        let line = |path: &str| format!("GET {path} HTTP/1.1\r\n");
        assert_eq!(
            back(&line("/login?code=abc%2Fd&state=s1"), "s1"),
            Back::Code("abc/d".into())
        );
        // another sign-in's state, no code, another path
        assert_eq!(
            back(&line("/login?code=abc&state=other"), "s1"),
            Back::Other
        );
        assert_eq!(back(&line("/login?state=s1"), "s1"), Back::Other);
        assert_eq!(back(&line("/login?code=&state=s1"), "s1"), Back::Other);
        assert_eq!(back(&line("/favicon.ico"), "s1"), Back::Other);
        assert_eq!(back(&line("/else?code=abc&state=s1"), "s1"), Back::Other);
        assert_eq!(back("", "s1"), Back::Other);
        assert_eq!(
            back(&line("/login?error=access_denied&state=s1"), "s1"),
            Back::Refused
        );
    }

    /// Asks `path` of the listener at `port` as a browser would, and gives the answer.
    fn asked(port: u16, path: &str) -> String {
        let mut browser = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(browser, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        let mut answer = String::new();
        let _ = browser.read_to_string(&mut answer);
        answer
    }

    #[test]
    fn the_browser_coming_back_ends_the_wait_and_other_requests_do_not() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let browser = std::thread::spawn(move || {
            let icon = asked(port, "/favicon.ico");
            let done = asked(port, "/login?code=the-code&state=s1");
            (icon, done)
        });
        let code = code(
            &listener,
            "s1",
            Duration::from_secs(10),
            &AtomicBool::new(false),
        );
        assert_eq!(code, Ok("the-code".into()));
        let (icon, done) = browser.join().unwrap();
        assert!(icon.starts_with("HTTP/1.1 404"));
        assert!(done.starts_with("HTTP/1.1 200 OK") && done.contains("Signed in"));
        // nobody comes: the wait ends by itself
        let nobody = code_of_nobody();
        assert_eq!(
            nobody,
            Err("nobody signed in on the page within five minutes".into())
        );
    }

    fn code_of_nobody() -> Result<String, String> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        code(
            &listener,
            "s1",
            Duration::from_millis(120),
            &AtomicBool::new(false),
        )
    }

    #[test]
    fn a_sign_in_that_is_given_up_stops_waiting_for_the_browser() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let stop = AtomicBool::new(true);
        let started = Instant::now();
        let stopped = code(&listener, "s1", Duration::from_secs(10), &stop);
        assert_eq!(stopped, Err(STOPPED.into()));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn a_refusal_on_the_page_ends_the_sign_in() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let browser =
            std::thread::spawn(move || asked(port, "/login?error=access_denied&state=s1"));
        let refused = code(
            &listener,
            "s1",
            Duration::from_secs(10),
            &AtomicBool::new(false),
        );
        assert!(refused.unwrap_err().contains("not allowed"));
        assert!(browser.join().unwrap().contains("Not signed in"));
    }

    #[test]
    fn the_page_to_open_is_the_services_with_the_way_back_and_a_challenge() {
        let sign_in = browser(5588).unwrap();
        let page = Url::parse(&sign_in.page).unwrap();
        assert_eq!(page.host_str(), Some("accounts.spotify.com"));
        let part = |name: &str| {
            let found = page.query_pairs().find(|(key, _)| key == name);
            found
                .map(|(_, value)| value.into_owned())
                .unwrap_or_default()
        };
        assert_eq!(part("client_id"), CLIENT_ID);
        assert_eq!(part("redirect_uri"), "http://127.0.0.1:5588/login");
        assert_eq!(part("response_type"), "code");
        assert_eq!(part("code_challenge_method"), "S256");
        assert!(!part("code_challenge").is_empty());
        assert_eq!(part("state"), sign_in.state);
        assert!(part("scope").contains("user-library-read") && part("scope").contains("streaming"));
        // Alpaca opens it: an address on the web, on one line
        assert!(
            sign_in.page.starts_with("https://") && !sign_in.page.contains(char::is_whitespace)
        );
    }

    #[test]
    fn nobody_is_signed_in_to_an_empty_store_and_sign_out_leaves_nothing() {
        let folder = std::env::temp_dir().join(format!("source-account-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let store = Store::at(&folder);
        assert_eq!(who(&store), None);
        // a credential as librespot keeps one: who it names is who is signed in
        let kept = r#"{"username":"a-listener","auth_type":1,"auth_data":"AAEC"}"#;
        store.keep(CREDENTIAL, kept.as_bytes()).unwrap();
        store
            .keep("library/known.txt", b"track\tx\tA Song\n")
            .unwrap();
        assert_eq!(who(&store).as_deref(), Some("a-listener"));
        sign_out(&store);
        assert_eq!(who(&store), None);
        assert!(!store.file("account").exists() && !store.file("library").exists());
    }
}
