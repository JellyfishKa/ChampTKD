//! Cue sounds, played from a dedicated thread so the worker never waits on audio.
//!
//! A file with the cue's name in the overrides directory wins over the bundled
//! sound; a file that does not decode falls back to the bundled one.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use champ_bout::SoundCue;
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player};

/// The longest the player waits for the audio output to open. A hung driver must not hold the
/// startup: past this the program goes on silent and says so in the log.
pub const OPEN_WAIT: Duration = Duration::from_secs(3);

/// The player once it has started, shared with the mat: cues before that are not played.
pub type SoundSlot = Arc<OnceLock<Arc<SoundPlayer>>>;

/// File name of the cue's sound, in the bundle and in the overrides directory.
/// `Silence` has no sound and gets an empty name.
pub fn sound_file_name(cue: SoundCue) -> &'static str {
    match cue {
        SoundCue::PowerOn => "power-on.wav",
        SoundCue::FrameFromPc => "frame-from-pc.wav",
        SoundCue::RoundStart => "round-start.wav",
        SoundCue::Stop => "stop.wav",
        SoundCue::LastSeconds => "last-seconds.wav",
        SoundCue::TechPauseEnd => "tech-pause-end.wav",
        SoundCue::EquipmentEnd => "equipment-end.wav",
        SoundCue::DoctorEnd => "doctor-end.wav",
        SoundCue::TulA => "tul-a.wav",
        SoundCue::TulB => "tul-b.wav",
        SoundCue::TulC => "tul-c.wav",
        SoundCue::TulD => "tul-d.wav",
        SoundCue::Silence => "",
    }
}

fn bundled(cue: SoundCue) -> Option<&'static [u8]> {
    Some(match cue {
        SoundCue::PowerOn => include_bytes!("../sounds/power-on.wav").as_slice(),
        SoundCue::FrameFromPc => include_bytes!("../sounds/frame-from-pc.wav"),
        SoundCue::RoundStart => include_bytes!("../sounds/round-start.wav"),
        SoundCue::Stop => include_bytes!("../sounds/stop.wav"),
        SoundCue::LastSeconds => include_bytes!("../sounds/last-seconds.wav"),
        SoundCue::TechPauseEnd => include_bytes!("../sounds/tech-pause-end.wav"),
        SoundCue::EquipmentEnd => include_bytes!("../sounds/equipment-end.wav"),
        SoundCue::DoctorEnd => include_bytes!("../sounds/doctor-end.wav"),
        SoundCue::TulA => include_bytes!("../sounds/tul-a.wav"),
        SoundCue::TulB => include_bytes!("../sounds/tul-b.wav"),
        SoundCue::TulC => include_bytes!("../sounds/tul-c.wav"),
        SoundCue::TulD => include_bytes!("../sounds/tul-d.wav"),
        SoundCue::Silence => return None,
    })
}

fn decodes(bytes: &[u8]) -> bool {
    Decoder::try_from(Cursor::new(bytes.to_vec())).is_ok()
}

/// The bytes to play for the cue: a decodable override, else the bundled sound.
fn load(cue: SoundCue, overrides_dir: &Path) -> Option<Vec<u8>> {
    let bundled = bundled(cue)?;
    if let Ok(own) = std::fs::read(overrides_dir.join(sound_file_name(cue))) {
        if decodes(&own) {
            return Some(own);
        }
        tracing::warn!(cue = ?cue, "sound override does not decode, using the bundled one");
    }
    Some(bundled.to_vec())
}

pub struct SoundPlayer {
    tx: Sender<SoundCue>,
    available: bool,
}

impl SoundPlayer {
    /// Never fails: with no output device, or one that does not answer within `OPEN_WAIT`, it
    /// logs once and stays silent.
    pub fn start(overrides_dir: PathBuf) -> SoundPlayer {
        SoundPlayer::start_with(
            overrides_dir,
            || DeviceSinkBuilder::open_default_sink().map_err(|e| e.to_string()),
            OPEN_WAIT,
        )
    }

    fn start_with(
        overrides_dir: PathBuf,
        open: impl FnOnce() -> Result<MixerDeviceSink, String> + Send + 'static,
        wait: Duration,
    ) -> SoundPlayer {
        let (tx, rx) = channel::<SoundCue>();
        let (ready_tx, ready_rx) = channel::<bool>();
        let spawned = std::thread::Builder::new()
            .name("sound".into())
            .spawn(move || {
                let mut sink = match open() {
                    Ok(sink) => sink,
                    Err(e) => {
                        tracing::warn!("no audio output, sounds stay silent: {e}");
                        let _ = ready_tx.send(false);
                        return;
                    }
                };
                sink.log_on_drop(false);
                let _ = ready_tx.send(true);
                // A new cue replaces the one playing: dropping its player stops it.
                let mut current: Option<Player> = None;
                while let Ok(cue) = rx.recv() {
                    let Some(bytes) = load(cue, &overrides_dir) else {
                        continue;
                    };
                    let Ok(source) = Decoder::try_from(Cursor::new(bytes)) else {
                        continue;
                    };
                    drop(current.take());
                    let player = Player::connect_new(sink.mixer());
                    player.append(source);
                    current = Some(player);
                }
            });
        let available = match spawned {
            Err(e) => {
                tracing::warn!("cannot start the sound thread, sounds stay silent: {e}");
                false
            }
            Ok(_) => match ready_rx.recv_timeout(wait) {
                Ok(ready) => ready,
                Err(RecvTimeoutError::Timeout) => {
                    tracing::warn!(
                        "the audio output did not answer in {} ms, sounds stay silent",
                        wait.as_millis()
                    );
                    false
                }
                Err(RecvTimeoutError::Disconnected) => false,
            },
        };
        SoundPlayer { tx, available }
    }

    /// `Silence` does nothing.
    pub fn play(&self, cue: SoundCue) {
        if self.available && cue != SoundCue::Silence {
            let _ = self.tx.send(cue);
        }
    }

    pub fn available(&self) -> bool {
        self.available
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUES: [SoundCue; 12] = [
        SoundCue::PowerOn,
        SoundCue::FrameFromPc,
        SoundCue::RoundStart,
        SoundCue::Stop,
        SoundCue::LastSeconds,
        SoundCue::TechPauseEnd,
        SoundCue::EquipmentEnd,
        SoundCue::DoctorEnd,
        SoundCue::TulA,
        SoundCue::TulB,
        SoundCue::TulC,
        SoundCue::TulD,
    ];

    #[test]
    fn every_cue_has_a_bundled_file() {
        let mut names = std::collections::HashSet::new();
        for cue in CUES {
            let name = sound_file_name(cue);
            assert!(name.ends_with(".wav"), "{cue:?}");
            assert!(names.insert(name), "duplicate name {name}");
            assert!(bundled(cue).is_some_and(|b| !b.is_empty()), "{cue:?}");
        }
    }

    #[test]
    fn every_bundled_wav_decodes() {
        for cue in CUES {
            assert!(decodes(bundled(cue).unwrap()), "{cue:?}");
        }
    }

    #[test]
    fn bad_override_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(sound_file_name(SoundCue::Stop)),
            b"not audio",
        )
        .unwrap();
        let bytes = load(SoundCue::Stop, dir.path()).unwrap();
        assert_eq!(bytes, bundled(SoundCue::Stop).unwrap());
    }

    #[test]
    fn good_override_wins() {
        let dir = tempfile::tempdir().unwrap();
        let own = bundled(SoundCue::TulA).unwrap().to_vec();
        std::fs::write(dir.path().join(sound_file_name(SoundCue::Stop)), &own).unwrap();
        assert_eq!(load(SoundCue::Stop, dir.path()).unwrap(), own);
    }

    #[test]
    fn an_audio_output_that_never_answers_leaves_the_player_silent() {
        let dir = tempfile::tempdir().unwrap();
        let began = std::time::Instant::now();
        let player = SoundPlayer::start_with(
            dir.path().to_path_buf(),
            || -> Result<MixerDeviceSink, String> {
                // A hung audio driver: opening never returns.
                loop {
                    std::thread::park();
                }
            },
            Duration::from_millis(200),
        );
        assert!(began.elapsed() < Duration::from_secs(2));
        assert!(!player.available());
        // Must not block or panic.
        player.play(SoundCue::Stop);
    }

    #[test]
    fn an_audio_output_that_fails_leaves_the_player_silent() {
        let dir = tempfile::tempdir().unwrap();
        let player = SoundPlayer::start_with(
            dir.path().to_path_buf(),
            || -> Result<MixerDeviceSink, String> { Err("no device".into()) },
            OPEN_WAIT,
        );
        assert!(!player.available());
    }

    #[test]
    fn silence_plays_nothing() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(SoundCue::Silence, dir.path()).is_none());
        // Must not panic with or without an output device.
        let player = SoundPlayer::start(dir.path().to_path_buf());
        player.play(SoundCue::Silence);
    }
}
