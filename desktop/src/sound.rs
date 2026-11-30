// SPDX-License-Identifier: GPL-3.0-or-later

//! A track's sound written to standard output as Alpaca reads it: 16-bit samples, two
//! channels, 44,100 a second, the low byte first, from a place in the track until its
//! end.
//!
//! librespot decodes as fast as its sink takes the samples, so the pipe to Alpaca is the
//! clock: a write waits while Alpaca has enough. When Alpaca closes the pipe (the track
//! was stopped, or another place in it asked for) the run ends without a word.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use librespot_core::spotify_uri::SpotifyUri;
use librespot_playback::audio_backend::{Sink, SinkError, SinkResult};
use librespot_playback::config::{Bitrate, PlayerConfig};
use librespot_playback::convert::Converter;
use librespot_playback::decoder::AudioPacket;
use librespot_playback::mixer::NoOpVolume;
use librespot_playback::player::{Player, PlayerEvent};

use crate::read::TRACK;
use crate::service::{self, Live};

/// How long a track may take to start before the run gives up.
const STARTS_WITHIN: Duration = Duration::from_secs(30);
/// How often the run looks whether Alpaca is still reading.
const LOOKED_EVERY: Duration = Duration::from_millis(200);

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

/// The sink librespot writes into: standard output.
struct Out {
    /// Set once nobody reads standard output any more.
    gone: Arc<AtomicBool>,
}

impl Sink for Out {
    /// Always `Ok`: librespot ends the whole program on an error here.
    fn stop(&mut self) -> SinkResult<()> {
        Ok(())
    }

    fn write(&mut self, packet: AudioPacket, converter: &mut Converter) -> SinkResult<()> {
        let samples = packet
            .samples()
            .map_err(|_| SinkError::OnWrite("no samples in the packet".into()))?;
        let written = std::io::stdout()
            .lock()
            .write_all(&bytes(samples, converter));
        written.map_err(|why| {
            self.gone.store(true, Ordering::Relaxed);
            SinkError::NotConnected(why.to_string())
        })
    }
}

/// Writes the sound of the track `id` from `from_ms` on to standard output, until the
/// track is over or nobody reads any more. It is asked for in the quality `quality`, in
/// thousands of bits a second; the service gives the nearest it has of the track.
///
/// # Errors
/// Says why there is no sound: the account cannot play, the service does not give the
/// track, or the connection was lost.
pub fn play(live: &Live, id: &str, from_ms: u32, quality: u32) -> Result<(), String> {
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
    let gone = Arc::new(AtomicBool::new(false));
    let sink = Out { gone: gone.clone() };
    let player = Player::new(config, session.clone(), Box::new(NoOpVolume), move || {
        Box::new(sink) as Box<dyn Sink>
    });
    // the events from before the load, so its first ones are not missed
    let mut events = player.get_player_event_channel();
    player.load(track, true, from_ms);
    let asked = Instant::now();
    let mut started = false;
    let ended = loop {
        let waited = live
            .runtime()
            .block_on(async { tokio::time::timeout(LOOKED_EVERY, events.recv()).await });
        match waited {
            Ok(Some(PlayerEvent::Playing { .. })) => started = true,
            Ok(Some(PlayerEvent::EndOfTrack { .. })) => break Ok(()),
            Ok(Some(PlayerEvent::Unavailable { .. })) => {
                break Err("the service does not give this track to play".to_string());
            }
            Ok(Some(_)) => {}
            Ok(None) => break Err("the player ended before the track did".to_string()),
            Err(_) if gone.load(Ordering::Relaxed) => break Ok(()),
            Err(_) if session.is_invalid() => {
                break Err("the connection to the service was lost".to_string());
            }
            Err(_) if !started && asked.elapsed() > STARTS_WITHIN => {
                break Err("the track did not start in time".to_string());
            }
            Err(_) => {}
        }
    };
    let _ = std::io::stdout().flush();
    // the player's thread may be held in a write nobody reads: the program's end ends it
    std::mem::forget(player);
    ended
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
            .chunks_exact(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        // full scale does not wrap round
        assert_eq!(read, [0, 16384, -32768, 32767, -8192]);
        assert_eq!(&written[2..4], &[0x00, 0x40]);
    }
}
