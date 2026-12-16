// SPDX-License-Identifier: GPL-3.0-or-later

//! A track's sound as Alpaca reads it: 16-bit samples, two channels, 44,100 a second, the
//! low byte first, from a place in the track until its end.
//!
//! librespot decodes as fast as its sink takes the samples. The sink hands them over a
//! channel that holds a few packets, so the reader is the clock: librespot waits while
//! the reader has enough. When the reader is dropped (the track was stopped, or another
//! place in it asked for) the player is ended without a word.

use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use librespot_core::spotify_uri::SpotifyUri;
use librespot_playback::audio_backend::{Sink, SinkError, SinkResult};
use librespot_playback::config::{Bitrate, PlayerConfig};
use librespot_playback::convert::Converter;
use librespot_playback::decoder::AudioPacket;
use librespot_playback::mixer::NoOpVolume;
use librespot_playback::player::{Player, PlayerEvent};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::read::TRACK;
use crate::service::{self, Live};

/// How long a track may take to start before it is given up.
const STARTS_WITHIN: Duration = Duration::from_secs(30);
/// How often the player's events are looked at between two of them.
const LOOKED_EVERY: Duration = Duration::from_millis(200);
/// How many packets of samples wait for the reader: a few tenths of a second.
const AHEAD: usize = 16;

/// What the sink hands the reader: samples as bytes, or why there are no more.
type Piece = Result<Vec<u8>, String>;

/// The samples as bytes: each as 16 bits, the low byte first.
fn bytes(samples: &[f64], converter: &mut Converter) -> Vec<u8> {
    let pcm = converter.f64_to_s16(samples);
    pcm.into_iter().flat_map(i16::to_le_bytes).collect()
}

/// The quality librespot asks for, for one in thousands of bits a second: the best for
/// any it has no name for.
fn bitrate(quality: u32) -> Bitrate {
    match quality {
        96 => Bitrate::Bitrate96,
        160 => Bitrate::Bitrate160,
        _ => Bitrate::Bitrate320,
    }
}

/// The sink librespot writes into: the channel to the reader.
struct Out {
    pieces: SyncSender<Piece>,
    /// Set once nobody reads any more.
    gone: Arc<AtomicBool>,
}

impl Sink for Out {
    /// Always `Ok`: librespot ends the whole program on an error here.
    fn stop(&mut self) -> SinkResult<()> {
        Ok(())
    }

    /// An error here pauses librespot's player, which is then ended.
    fn write(&mut self, packet: AudioPacket, converter: &mut Converter) -> SinkResult<()> {
        let samples = packet
            .samples()
            .map_err(|_| SinkError::OnWrite("no samples in the packet".into()))?;
        let sent = self.pieces.send(Ok(bytes(samples, converter)));
        sent.map_err(|_| {
            self.gone.store(true, Ordering::Relaxed);
            SinkError::NotConnected("nobody reads the sound".into())
        })
    }
}

/// A track's sound, read as it is decoded.
pub struct Sound {
    pieces: Receiver<Piece>,
    /// The piece being read, and how much of it was.
    piece: Vec<u8>,
    at: usize,
}

impl Read for Sound {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        while self.at == self.piece.len() {
            match self.pieces.recv() {
                Ok(Ok(piece)) => (self.piece, self.at) = (piece, 0),
                Ok(Err(why)) => return Err(io::Error::other(why)),
                // the player ended: the track is over
                Err(_) => return Ok(0),
            }
        }
        let n = into.len().min(self.piece.len() - self.at);
        into[..n].copy_from_slice(&self.piece[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// Waits on the player's `events` until the track is over, the reader is `gone`, or the
/// track cannot be played, and says why in that case.
fn watch(
    live: &Live,
    events: &mut UnboundedReceiver<PlayerEvent>,
    gone: &AtomicBool,
) -> Result<(), String> {
    let asked = Instant::now();
    let mut started = false;
    loop {
        let waited = live
            .runtime()
            .block_on(async { tokio::time::timeout(LOOKED_EVERY, events.recv()).await });
        match waited {
            Ok(Some(PlayerEvent::Playing { .. })) => started = true,
            Ok(Some(PlayerEvent::EndOfTrack { .. })) => return Ok(()),
            Ok(Some(PlayerEvent::Unavailable { .. })) => {
                return Err("the service does not give this track to play".into());
            }
            Ok(Some(_)) => {}
            Ok(None) => return Err("the player ended before the track did".into()),
            Err(_) if gone.load(Ordering::Relaxed) => return Ok(()),
            Err(_) if live.session().is_invalid() => {
                return Err("the connection to the service was lost".into());
            }
            Err(_) if !started && asked.elapsed() > STARTS_WITHIN => {
                return Err("the track did not start in time".into());
            }
            Err(_) => {}
        }
    }
}

/// The sound of the track `id` from `from_ms` on, once it starts. It is asked for in the
/// quality `quality`, in thousands of bits a second; the service gives the nearest it has
/// of the track.
///
/// # Errors
/// Says why there is no sound: the account cannot play, the service does not give the
/// track, or the connection was lost.
pub fn open(live: Arc<Live>, id: &str, from_ms: u32, quality: u32) -> Result<Sound, String> {
    let track =
        SpotifyUri::from_uri(&format!("{TRACK}{id}")).map_err(|_| "there is no such track")?;
    let session = live.session().clone();
    let kind = live.runtime().block_on(service::kind(&session));
    if kind.is_some_and(|kind| kind != "premium") {
        return Err("this account is not Premium: the service plays here for Premium only".into());
    }
    let config = PlayerConfig {
        bitrate: bitrate(quality),
        ..PlayerConfig::default()
    };
    let (sender, pieces) = sync_channel(AHEAD);
    let gone = Arc::new(AtomicBool::new(false));
    let sink = Out {
        pieces: sender.clone(),
        gone: Arc::clone(&gone),
    };
    let player = Player::new(config, session, Box::new(NoOpVolume), move || {
        Box::new(sink) as Box<dyn Sink>
    });
    // the events from before the load, so its first ones are not missed
    let mut events = player.get_player_event_channel();
    player.load(track, true, from_ms);
    let watched = move || {
        let ended = watch(&live, &mut events, &gone);
        // its thread ends, and with it the sink: what it wrote is read before the end
        drop(player);
        if let Err(why) = ended {
            let _ = sender.send(Err(why));
        }
    };
    std::thread::Builder::new()
        .name("track".into())
        .spawn(watched)
        .map_err(|e| format!("could not play: {e}"))?;
    // the first samples, or why there are none: a track that cannot be played fails here
    let mut sound = Sound {
        pieces,
        piece: Vec::new(),
        at: 0,
    };
    match sound.pieces.recv() {
        Ok(Ok(piece)) => sound.piece = piece,
        Ok(Err(why)) => return Err(why),
        Err(_) => {}
    }
    Ok(sound)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_quality_that_can_be_set_is_one_librespot_asks_for() {
        let asked: Vec<Bitrate> = crate::settings::QUALITIES.map(bitrate).to_vec();
        assert!(matches!(
            asked[..],
            [Bitrate::Bitrate96, Bitrate::Bitrate160, Bitrate::Bitrate320]
        ));
    }

    #[test]
    fn samples_are_written_as_16_bits_the_low_byte_first() {
        let mut plain = Converter::new(None);
        let written = bytes(&[0.0, 0.5, -1.0, 1.0, -0.25], &mut plain);
        let read: Vec<i16> = written
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| i16::from_le_bytes(pair))
            .collect();
        // full scale does not wrap round
        assert_eq!(read, [0, 16384, -32768, 32767, -8192]);
        assert_eq!(&written[2..4], &[0x00, 0x40]);
    }
}
