//! Plays one audio file for the preview, through the decoders Windows ships.

#[cfg(windows)]
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
#[cfg(windows)]
use windows::{
    Foundation::TimeSpan,
    Media::{
        Core::MediaSource,
        Playback::{MediaPlaybackState, MediaPlayer},
    },
    Storage::Streams::{DataWriter, InMemoryRandomAccessStream},
    core::HSTRING,
};

pub fn mime_for(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" | "aac" => "audio/mp4",
        "flac" => "audio/flac",
        "ogg" | "oga" | "opus" => "audio/ogg",
        _ => return None,
    })
}

pub fn video_mime_for(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "ogv" => "video/ogg",
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Playback {
    pub playing: bool,
    pub position: f32,
    pub duration: f32,
}

#[cfg(windows)]
#[derive(Debug)]
pub struct AudioPlayer {
    player: MediaPlayer,
    /// When it was last told to do something, which Windows does a moment later.
    touched: Mutex<Option<Instant>>,
}

#[cfg(windows)]
pub(crate) fn source_of(bytes: &[u8], mime: &str) -> windows::core::Result<MediaSource> {
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream)?;
    writer.WriteBytes(bytes)?;
    writer.StoreAsync()?.join()?;
    writer.DetachStream()?;
    stream.Seek(0)?;
    MediaSource::CreateFromStream(&stream, &HSTRING::from(mime))
}

#[cfg(windows)]
impl AudioPlayer {
    const TICKS_PER_SECOND: f32 = 10_000_000.0;

    pub fn open(bytes: &[u8], mime: &str) -> Result<Self, String> {
        Self::start(|| source_of(bytes, mime), |_| Ok(()))
    }

    /// Opens a source. `set_up` changes the player before it starts reading.
    pub(crate) fn start(
        source: impl FnOnce() -> windows::core::Result<MediaSource>,
        set_up: impl FnOnce(&MediaPlayer) -> windows::core::Result<()>,
    ) -> Result<Self, String> {
        let open = || -> windows::core::Result<Self> {
            let player = Self { player: MediaPlayer::new()?, touched: Mutex::new(None) };
            // Media keys belong to the user's music, not to a file preview.
            player.player.CommandManager()?.SetIsEnabled(false)?;
            set_up(&player.player)?;
            player.player.SetSource(&source()?)?;
            Ok(player)
        };
        let player = open().map_err(|e| format!("無法播放：{}", e.message()))?;
        // The length is known once Windows has decoded the start. Without it, it cannot play.
        let until = Instant::now() + Duration::from_secs(5);
        while player.state().duration <= 0.0 {
            if Instant::now() > until {
                return Err("無法播放這種格式".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(player)
    }

    pub fn toggle(&self) {
        self.touch();
        let _ = if self.state().playing { self.player.Pause() } else { self.player.Play() };
    }

    pub fn pause(&self) {
        let _ = self.player.Pause();
    }

    fn touch(&self) {
        *self.touched.lock().unwrap() = Some(Instant::now());
    }

    /// Whether what is on screen is about to change.
    pub fn moving(&self) -> bool {
        self.state().playing || self.touched.lock().unwrap().is_some_and(|at| at.elapsed() < Duration::from_secs(1))
    }

    /// Jumps to a share of the length, from 0 to 1.
    pub fn seek(&self, share: f32) {
        self.touch();
        let at = self.state().duration * share.clamp(0.0, 1.0);
        let at = TimeSpan { Duration: (at * Self::TICKS_PER_SECOND) as i64 };
        let _ = self.player.PlaybackSession().and_then(|s| s.SetPosition(at));
    }

    pub fn state(&self) -> Playback {
        let read = || -> windows::core::Result<Playback> {
            let session = self.player.PlaybackSession()?;
            Ok(Playback {
                playing: matches!(
                    session.PlaybackState()?,
                    MediaPlaybackState::Playing | MediaPlaybackState::Buffering
                ),
                position: session.Position()?.Duration as f32 / Self::TICKS_PER_SECOND,
                duration: session.NaturalDuration()?.Duration as f32 / Self::TICKS_PER_SECOND,
            })
        };
        read().unwrap_or_default()
    }
}

#[cfg(windows)]
impl Drop for AudioPlayer {
    fn drop(&mut self) {
        let _ = self.player.Close();
    }
}

#[cfg(not(windows))]
#[derive(Debug)]
pub struct AudioPlayer;

#[cfg(not(windows))]
impl AudioPlayer {
    pub fn open(_bytes: &[u8], _mime: &str) -> Result<Self, String> {
        Err("這個平台不支援音訊預覽".into())
    }
    pub fn toggle(&self) {}
    pub fn pause(&self) {}
    pub fn seek(&self, _share: f32) {}
    pub fn moving(&self) -> bool {
        false
    }
    pub fn state(&self) -> Playback {
        Playback::default()
    }
}

/// `m:ss`
pub fn clock(seconds: f32) -> String {
    let seconds = seconds.max(0.0) as u32;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(all(test, windows))]
#[test]
fn reads_the_length_of_a_wav_and_seeks() {
    let samples = 8000u32 * 2;
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + samples).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    for (value, wide) in [(1u32, false), (1, false), (8000, true), (8000, true), (1, false), (8, false)] {
        if wide {
            wav.extend(value.to_le_bytes());
        } else {
            wav.extend((value as u16).to_le_bytes());
        }
    }
    wav.extend(b"data");
    wav.extend(samples.to_le_bytes());
    wav.resize(wav.len() + samples as usize, 128);

    let player = AudioPlayer::open(&wav, "audio/wav").unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    assert!((player.state().duration - 2.0).abs() < 0.1, "{:?}", player.state());
    player.seek(0.5);
    while player.state().position < 0.9 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!((player.state().position - 1.0).abs() < 0.1, "{:?}", player.state());
    // Jumping back and forth works while it plays, too.
    player.seek(0.0);
    player.toggle();
    while !player.state().playing && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    player.seek(0.75);
    std::thread::sleep(Duration::from_millis(200));
    assert!(player.state().position > 1.4, "{:?}", player.state());
    assert_eq!(clock(75.4), "1:15");
}
