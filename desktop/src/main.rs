// SPDX-License-Identifier: GPL-3.0-or-later

//! A music source for Alpaca on the desktop: the listener's library at a streaming
//! service, through librespot. Alpaca starts this program for every question and every
//! track and reads what it writes on standard output:
//!
//! ```text
//! describe                      what it is
//! ask <kind> <id> <page>        a page of what the listener has, a line each
//! audio <track> <milliseconds>  the track's sound from there on
//! picture <track>               the cover of the track's album
//! account                       who is signed in
//! account in                    signs the listener in, in the browser on this computer
//! account in code               the same by a code typed on the service's page, on any
//!                               device
//! account out                   forgets who was signed in
//! ```
//!
//! What it cannot do it says in one line on its standard error and ends with a failure;
//! Alpaca shows that line to the listener. What it keeps between runs is in the folder
//! Alpaca names in `ALPACA_SOURCE_DATA` ([`store`]).

mod account;
mod library;
mod lines;
mod read;
mod service;
mod sound;
mod store;

use std::cell::OnceCell;
use std::io::Write;
use std::process::ExitCode;

use librespot_protocol::context::Context;
use librespot_protocol::context_page::ContextPage;
use librespot_protocol::metadata;
use librespot_protocol::playlist4_external::SelectedListContent;

use crate::read::TRACK;
use crate::service::{Live, Service};
use crate::store::Store;

/// Where the service keeps its pictures, by a picture's id.
const PICTURES: &str = "https://i.scdn.co/image/";
/// The largest picture taken, in bytes.
const LARGEST: usize = 16 * 1024 * 1024;

/// The service, with its session opened by the first question that needs it: a question
/// answered from the store opens none.
struct Later<'a> {
    store: &'a Store,
    live: OnceCell<Result<Live, String>>,
}

impl Later<'_> {
    fn live(&self) -> Result<&Live, String> {
        let live = self.live.get_or_init(|| Live::open(self.store));
        live.as_ref().map_err(Clone::clone)
    }
}

impl Service for Later<'_> {
    fn user(&self) -> Result<String, String> {
        self.live()?.user()
    }

    fn context(&self, uri: &str) -> Result<Context, String> {
        self.live()?.context(uri)
    }

    fn page(&self, url: &str) -> Result<ContextPage, String> {
        self.live()?.page(url)
    }

    fn tracks(&self, uris: &[String]) -> Result<Vec<(String, metadata::Track)>, String> {
        self.live()?.tracks(uris)
    }

    fn rootlist(&self) -> Result<SelectedListContent, String> {
        self.live()?.rootlist()
    }
}

/// The cover of the album of the track `id`: a JPEG file's bytes, fetched from the
/// service's pictures. The track is one an earlier answer named, as a rule, and then
/// no session is opened for it.
fn picture(store: &Store, id: &str) -> Result<Vec<u8>, String> {
    let known = library::kept(store, id).or_else(|| {
        let later = Later {
            store,
            live: OnceCell::new(),
        };
        let named = library::named(&later, store, &[format!("{TRACK}{id}")]).ok()?;
        named.into_iter().next()
    });
    let cover = known.map(|track| track.cover).unwrap_or_default();
    if cover.is_empty() || !cover.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("there is no picture of this track".into());
    }
    let runtime = service::runtime()?;
    let fetched = runtime.block_on(async {
        let answer = reqwest::get(format!("{PICTURES}{cover}")).await?;
        answer.error_for_status()?.bytes().await
    });
    let bytes = fetched.map_err(|e| format!("the picture could not be fetched: {e}"))?;
    if bytes.is_empty() || bytes.len() > LARGEST {
        return Err("there is no picture of this track".into());
    }
    Ok(bytes.to_vec())
}

/// Does what `args` ask and writes the answer to standard output.
fn run(args: &[&str]) -> Result<(), String> {
    let store = Store::open()?;
    let mut out = std::io::stdout();
    match args {
        ["describe"] => println!("api\t1\nname\tLibrespot"),
        ["account"] => println!("{}", lines::account(account::who(&store).as_deref())),
        ["account", "in"] => account::sign_in(&store, &mut out, false)?,
        // not asked by Alpaca: for a listener whose browser is on another device
        ["account", "in", "code"] => account::sign_in(&store, &mut out, true)?,
        ["account", "out"] => account::sign_out(&store),
        ["ask", kind, about, page] => {
            let later = Later {
                store: &store,
                live: OnceCell::new(),
            };
            let page = page.parse().unwrap_or(0);
            let answer = library::answer(&later, &store, kind, about, page)?;
            let _ = out.write_all(answer.as_bytes());
        }
        ["audio", track, from] => {
            let live = Live::open(&store)?;
            sound::play(&live, track, from.parse().unwrap_or(0))?;
        }
        ["picture", track] => {
            let bytes = picture(&store, track)?;
            let _ = out.write_all(&bytes);
        }
        _ => return Err("this is asked in a way the program does not know".into()),
    }
    let _ = out.flush();
    Ok(())
}

fn main() -> ExitCode {
    // a program that breaks says so in one line, as it says any other failure
    std::panic::set_hook(Box::new(|broke| {
        let what = broke.payload();
        let said = what.downcast_ref::<&str>().map(|said| (*said).to_string());
        let said = said.or_else(|| what.downcast_ref::<String>().cloned());
        eprintln!("the program broke: {}", said.unwrap_or_default());
    }));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = run(&args);
    if let Err(why) = &done {
        eprintln!("{}", why.replace(['\n', '\r'], " "));
    }
    // the session and the player are not waited for: the program's end ends them
    let _ = std::io::stdout().flush();
    std::process::exit(i32::from(done.is_err()))
}
