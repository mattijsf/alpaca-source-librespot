// SPDX-License-Identifier: GPL-3.0-or-later

//! The Librespot source as an Alpaca plugin on the desktop. Alpaca starts it the first time
//! it asks anything, keeps it running, and asks in frames over standard input and output
//! (`alpaca_sources::plugin`); it ends when Alpaca closes its standard input.
//!
//! ```text
//! alpaca-source-librespot                 the plugin, as Alpaca starts it
//! alpaca-source-librespot sign-in code    signs in by a code typed on the service's page,
//!                                         from a terminal: for a computer with no browser
//! ```
//!
//! What goes wrong it says in one line on standard error, which Alpaca shows the listener.

use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use alpaca_source_librespot::Librespot;
use alpaca_sources::Step;

fn main() -> ExitCode {
    // a plugin that breaks says so in one line and ends: Alpaca fails what waited with
    // that line and starts it again, where half a plugin would leave a question unanswered
    std::panic::set_hook(Box::new(|broke| {
        let what = broke.payload();
        let said = what.downcast_ref::<&str>().map(|said| (*said).to_string());
        let said = said.or_else(|| what.downcast_ref::<String>().cloned());
        eprintln!("the plugin broke: {}", said.unwrap_or_default());
        std::process::exit(101);
    }));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = Librespot::open().and_then(|source| match args[..] {
        [] => alpaca_sources::plugin::serve(Arc::new(source)).map_err(|e| e.to_string()),
        ["sign-in", "code"] => {
            let mut told = |step: Step| match step {
                Step::Open(page) => println!("Open {page}"),
                Step::Say(said) => println!("{said}"),
            };
            source.sign_in_by_code(&AtomicBool::new(false), &mut told)?;
            println!("Signed in");
            Ok(())
        }
        _ => Err("this is asked in a way the program does not know".into()),
    });
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{}", why.replace(['\n', '\r'], " "));
            ExitCode::FAILURE
        }
    }
}
