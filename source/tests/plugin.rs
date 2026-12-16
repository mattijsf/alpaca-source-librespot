// SPDX-License-Identifier: GPL-3.0-or-later

//! The program as Alpaca finds and asks it: installed in a folder of a `Sources` folder
//! with its `source.txt`, started once, asked in frames. Nobody is signed in, so nothing
//! is asked of the service.

use std::path::PathBuf;
use std::sync::Arc;

use alpaca_sources::{Account, MusicSource, Question};

/// A `Sources` folder with this source installed in it, and a folder for what Alpaca
/// gives sources to keep.
fn installed(name: &str) -> (PathBuf, PathBuf) {
    let at = std::env::temp_dir().join(format!("source-plugin-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&at);
    let folder = at.join("Sources/librespot");
    std::fs::create_dir_all(&folder).unwrap();
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    std::fs::copy(here.join("source.txt"), folder.join("source.txt")).unwrap();
    let program = PathBuf::from(env!("CARGO_BIN_EXE_alpaca-source-librespot"));
    std::fs::copy(&program, folder.join(program.file_name().unwrap())).unwrap();
    (at.join("Sources"), at.join("Source Data"))
}

fn found(name: &str) -> Arc<dyn MusicSource> {
    let (sources, kept) = installed(name);
    let mut found = alpaca_sources::find(&sources, Some(&kept));
    assert_eq!(found.len(), 1, "the source is found");
    found.remove(0)
}

#[test]
fn the_source_is_a_plugin_alpaca_finds_and_asks() {
    let source = found("asked");
    assert_eq!(source.name(), "Librespot");
    assert_eq!(source.account(), Account::Out);
    // what needs the service says how to sign in
    let asked = source.ask(&Question::Tracks(String::new()), 0);
    assert!(asked.unwrap_err().contains("sign in"));
    assert!(source.audio("4uLU6hMCjMI75M1A2tKUQC", 0).is_err());
    assert!(source.picture("4uLU6hMCjMI75M1A2tKUQC").is_err());
    assert!(source.track_detail("4uLU6hMCjMI75M1A2tKUQC").is_err());
    assert!(source.artwork("4uLU6hMCjMI75M1A2tKUQC", "unknown-slot").is_err());
    // what the service files nothing in, the source does not know
    let folders = source.ask(&Question::Folders, 0).unwrap();
    assert!(folders.unknown && folders.tracks.is_empty());
    assert!(source.ask(&Question::Genres, 0).unwrap().unknown);
    // the listener's albums are Alpaca's to make from the tracks
    let albums = source.ask(&Question::Albums(String::new()), 0).unwrap();
    assert!(albums.tracks.is_empty() && albums.groups.is_empty() && !albums.unknown);
    assert!(source.sign_out().is_ok());
}

#[test]
fn the_quality_is_set_and_kept_by_the_plugin() {
    let (sources, kept) = installed("quality");
    let source = alpaca_sources::find(&sources, Some(&kept)).remove(0);
    let quality = |source: &dyn MusicSource| source.settings().unwrap()[0].value.spelled();
    assert_eq!(quality(&*source), "320");
    source.set("quality", "96").unwrap();
    assert_eq!(quality(&*source), "96");
    assert!(source.set("quality", "128").unwrap_err().contains("128"));
    // a new run of the program finds what was set
    drop(source);
    let again = alpaca_sources::find(&sources, Some(&kept)).remove(0);
    assert_eq!(quality(&*again), "96");
}
