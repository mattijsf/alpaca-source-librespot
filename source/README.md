# Librespot for Alpaca

A music source for [Alpaca](https://github.com/mattijsf/alpaca), built on the same pinned
and patched librespot as the Android source in this repository. It is a crate that
answers Alpaca's contract ([alpaca-sources](https://github.com/mattijsf/alpaca-sources)),
and a program that serves it as a plugin on macOS, Windows and Linux: Alpaca starts it the
first time it asks anything, keeps it running and asks in frames over its standard input
and output. One session with the service is kept for every question and every track.

| Asked | Answered |
| --- | --- |
| the tracks | the songs you liked and the tracks of the albums you saved, 500 a page |
| the playlists | your playlists |
| the artists | the artists you follow |
| an artist's albums | its albums, then its singles |
| a group's tracks | the tracks of a playlist, an album or an artist; of a list the service makes up as it goes, what it makes up now |
| a search | up to 100 tracks, and the albums and artists among them |
| one track | that track |
| the stamp | a text that changes when your liked songs, saved albums or followed artists do |
| folders, genres | `unknown`: the service files tracks in neither |
| a track's sound | from a point: 16-bit, stereo, 44,100 Hz |
| a picture | the cover of a track's album, or of an album; artist portraits via multi-slot artwork |
| track detail | extended tags (label, release date, type, ISRC, copyright, credits), technical info, artwork slots, and liked status |
| the account | who is signed in; signing in and out |
| the settings | the quality, 96, 160 or 320 kbit/s, for the tracks played from then on |

A Premium account is required.

## Signing in

In Alpaca, Preferences > Sources > Sign In… opens the service's own page in your browser.
After you allow it there, the browser comes back to this computer (`127.0.0.1`, port 5588
or 8898) and the program has what it needs. It never sees your password. Where neither
port is free, Alpaca shows a code to type on the service's page instead. On a computer
with no browser, sign in from a terminal, with the folder Alpaca gives the source:

```bash
ALPACA_SOURCE_DATA="<Alpaca's folder>/Source Data/librespot" ./alpaca-source-librespot sign-in code
```

It says the page to open, on any device, and the code to type there.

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
answers made up. Sound is asked for at 320 kbps where the track has it; on the session
already open a track starts in about half a second.

## Build

A Rust toolchain, 1.85 or later, and the submodule:

```bash
git submodule update --init
source/tools/patch.sh           # the patches in app/third_party/patches, as the Android build applies them
cd source
cargo test                      # recorded answers and the plugin as Alpaca asks it; no account needed
cargo build --release           # for this computer
tools/build-windows.sh          # for Windows on ARM from a Mac or Linux, with zig; ARCH=x86_64 for Intel and AMD
```

## Install

In Alpaca Desktop, open **Settings > Music Sources > Install from GitHub…** and enter
`mattijsf/alpaca-source-librespot` (or download a release `.zip` and use **Install from File…**).

To install a local build manually, make a folder `librespot` in Alpaca's Sources folder
(Settings > Music Sources > Open Folder) and put `source.txt` and the program
(`target/release/alpaca-source-librespot`, on Windows `alpaca-source-librespot.exe`) in it.
The same `source.txt` serves every system.

## Code

| File | What |
| --- | --- |
| `src/lib.rs` | the source: Alpaca's contract, and the session kept for it |
| `src/main.rs` | the plugin, and a sign-in from a terminal; a failure is one line on standard error |
| `src/lines.rs` | the lines answers are kept in |
| `src/store.rs` | the folder for what is kept between runs |
| `src/service.rs` | what is asked of the service, and the librespot session that asks it |
| `build.rs` | generates the service's collection messages, which librespot carries as a `.proto` file only |
| `src/read.rs` | the service's answers into tracks and groups |
| `src/library.rs` | the answers to Alpaca's questions, with what is kept between runs |
| `src/sound.rs` | a track's sound, read as it is decoded |
| `src/account.rs` | signing in and out |
| `tests/plugin.rs` | the program installed and asked as Alpaca asks it |
| `tests/recorded/` | answers recorded from the service, the ones the Android tests read too |
| `tools/` | the patches applied, and the build for Windows |
