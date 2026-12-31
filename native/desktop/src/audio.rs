//! Plays one audio file for the preview, through the decoders Windows ships.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tavcode_client_core::media::Playback;
use tavcode_client_ui::platform::MediaPlayer as _;
use windows::{
    Foundation::{TimeSpan, TypedEventHandler},
    Media::{
        Core::MediaSource,
        Playback::{MediaPlaybackState, MediaPlayer, MediaPlayerFailedEventArgs},
    },
    Storage::Streams::{DataWriter, InMemoryRandomAccessStream},
    core::{HRESULT, HSTRING},
};

const MF_E_NO_AUDIO_PLAYBACK_DEVICE: HRESULT = HRESULT(0xC00D36FA_u32 as i32);

#[derive(Debug)]
pub struct AudioPlayer {
    player: MediaPlayer,
    /// When it was last told to do something, which Windows does a moment later.
    touched: Mutex<Option<Instant>>,
}

pub(crate) fn source_of(bytes: &[u8], mime: &str) -> windows::core::Result<MediaSource> {
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream)?;
    writer.WriteBytes(bytes)?;
    writer.StoreAsync()?.join()?;
    writer.DetachStream()?;
    stream.Seek(0)?;
    MediaSource::CreateFromStream(&stream, &HSTRING::from(mime))
}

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
        let failure = Arc::new(Mutex::new(None));
        let failed = failure.clone();
        let open = || -> windows::core::Result<Self> {
            let player = Self { player: MediaPlayer::new()?, touched: Mutex::new(None) };
            // Media keys belong to the user's music, not to a file preview.
            player.player.CommandManager()?.SetIsEnabled(false)?;
            player.player.MediaFailed(&TypedEventHandler::new(
                move |_, args: windows::core::Ref<MediaPlayerFailedEventArgs>| {
                    let args = args.ok()?;
                    *failed.lock().unwrap() = Some(args.ExtendedErrorCode()?);
                    Ok(())
                },
            ))?;
            set_up(&player.player)?;
            player.player.SetSource(&source()?)?;
            Ok(player)
        };
        let player = open().map_err(|e| format!("無法播放：{}", e.message()))?;
        // The length is known once Windows has decoded the start. Without it, it cannot play.
        let until = Instant::now() + Duration::from_secs(5);
        while player.state().duration <= 0.0 {
            match *failure.lock().unwrap() {
                Some(MF_E_NO_AUDIO_PLAYBACK_DEVICE) => return Err("這台電腦沒有可用的音效裝置".into()),
                Some(_) => return Err("無法播放這種格式".into()),
                None if Instant::now() > until => return Err("無法播放：Windows 沒有回應".into()),
                None => {}
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(player)
    }

    fn touch(&self) {
        *self.touched.lock().unwrap() = Some(Instant::now());
    }
}

impl tavcode_client_ui::platform::MediaPlayer for AudioPlayer {
    fn toggle(&self) {
        self.touch();
        let _ = if self.state().playing { self.player.Pause() } else { self.player.Play() };
    }

    fn pause(&self) {
        let _ = self.player.Pause();
    }

    fn moving(&self) -> bool {
        self.state().playing || self.touched.lock().unwrap().is_some_and(|at| at.elapsed() < Duration::from_secs(1))
    }

    fn seek(&self, share: f32) {
        self.touch();
        let at = self.state().duration * share.clamp(0.0, 1.0);
        let at = TimeSpan { Duration: (at * Self::TICKS_PER_SECOND) as i64 };
        let _ = self.player.PlaybackSession().and_then(|s| s.SetPosition(at));
    }

    fn state(&self) -> Playback {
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

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        let _ = self.player.Close();
    }
}

#[cfg(test)]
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
}
