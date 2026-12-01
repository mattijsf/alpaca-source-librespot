# Librespot for Alpaca on the desktop

A music source for [Alpaca](https://github.com/mattijsf/alpaca) on macOS, Windows and
Linux, built on the same pinned and patched librespot as the Android source in this
repository. It is one program. Alpaca starts it for every question and every track, and
reads its answers from standard output:

| Asked | Answered |
| --- | --- |
| `describe` | what it is |
| `ask tracks "" <page>` | the songs you liked and the tracks of the albums you saved, 500 a page |
| `ask playlists "" <page>` | your playlists |
| `ask artists "" <page>` | the artists you follow |
| `ask albums <artist> <page>` | an artist's albums, then its singles |
| `ask tracks <group> <page>` | the tracks of a playlist, an album or an artist; of a list the service makes up as it goes, what it makes up now |
| `ask search <words> 0` | up to 100 tracks, and the albums and artists among them |
| `ask track <id> 0` | one track |
| `ask stamp "" 0` | a text that changes when your liked songs, saved albums or followed artists do |
| `audio <track> <milliseconds>` | the track's sound from there: 16-bit, stereo, 44,100 Hz |
| `picture <track>` | the cover of the track's album |
| `picture album:<id>` | the cover of an album |
| `account`, `account in`, `account out` | who is signed in, signing in, signing out |
| `settings` | what you can set: the quality, 96, 160 or 320 kbit/s |
| `set quality <kbit/s>` | sets it, for the tracks played from then on |

A Premium account is required. The contract is Alpaca's
[`core/sources`](https://github.com/mattijsf/alpaca/tree/main/core/sources).

## Signing in

In Alpaca, Preferences > Sources > Sign In… opens the service's own page in your browser.
After you allow it there, the browser comes back to this computer (`127.0.0.1`, port 5588
or 8898) and the program has what it needs. It never sees your password. Where neither
port is free, Alpaca shows a code to type on the service's page instead; `account in code`
asks for that way on purpose, for a browser on another device.

Sign Out forgets the sign-in and everything fetched for it.

## What it keeps

Everything is in the folder Alpaca names in `ALPACA_SOURCE_DATA`, apart from the program,
so a newer copy of the program finds it. On macOS and Linux the folder and its files are
readable by you alone (modes 0700 and 0600).

| File | Holds |
| --- | --- |
| `account/credentials.json` | the credential later runs sign in with |
| `device.txt` | the id this computer has at the service, the same on every run |
| `settings.txt` | what you set: the quality |
| `library/known.txt` | every track named so far, so its metadata is asked for once |
| `library/albums.txt` | which tracks each saved album has, so an album is asked about once |
| `library/liked.txt` | the ids of the tracks you have as last read: liked songs, then saved albums |
| `library/mark.txt` | the service's mark of when they were read, to ask whether anything changed since |
| `library/artists.txt` | the artists you follow as last read, each id with its name |
| `library/artists-mark.txt` | the service's mark of when those were read |
| `library/shown/` | the last answer to each question, which its later pages are cut from |

A library of tens of thousands of tracks is one session for its first page and none for
the rest. The stamp is two requests while nothing changed. Metadata is kept every 2,000
tracks, so a first listing that is stopped goes on from there.

With 60,000 liked songs and 3,000 saved albums the first listing is about 525 requests
(210 for what is saved, 15 for the albums, 300 for the tracks) and 1.1 s of the program's
own work; a later page is 3 ms. Those figures are from
`cargo test --release a_large_library -- --ignored --nocapture`, with the service's
answers made up. Sound opens a session for each track, and is asked for at 320 kbps where the
track has it.

## Build

A Rust toolchain, 1.85 or later, and the submodule:

```bash
git submodule update --init
desktop/tools/patch.sh          # the patches in app/third_party/patches, as the Android build applies them
cd desktop
cargo test                      # recorded answers; no account needed
cargo build --release
```

## Install

Make a folder `librespot` in Alpaca's Sources folder (Preferences > Sources > Show Sources
Folder) and put `source.txt` and `target/release/alpaca-source-librespot` in it.

## Code

| File | What |
| --- | --- |
| `src/main.rs` | the verbs; a failure is one line on standard error |
| `src/lines.rs` | the lines Alpaca reads |
| `src/store.rs` | the folder for what is kept between runs |
| `src/service.rs` | what is asked of the service, and the librespot session that asks it |
| `build.rs` | generates the service's collection messages, which librespot carries as a `.proto` file only |
| `src/read.rs` | the service's answers into tracks and groups |
| `src/library.rs` | the answers to Alpaca's questions, with what is kept between runs |
| `src/sound.rs` | a track's sound to standard output |
| `src/account.rs` | signing in and out |
| `tests/recorded/` | answers recorded from the service, the ones the Android tests read too |
