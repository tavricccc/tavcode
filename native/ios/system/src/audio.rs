//! Voice recording to WAV, and playback.

use std::{path::Path, time::Duration};

use objc2::{
    AnyThread, DefinedClass, define_class, msg_send,
    rc::Retained,
    runtime::{NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_avf_audio::{
    AVAudioPlayer, AVAudioPlayerDelegate, AVAudioRecorder, AVAudioSession, AVAudioSessionCategory,
    AVAudioSessionCategoryOptions, AVAudioSessionCategoryPlayAndRecord,
    AVAudioSessionCategoryPlayback, AVAudioSessionModeDefault, AVAudioSessionSetActiveOptions,
    AVFormatIDKey, AVLinearPCMBitDepthKey, AVLinearPCMIsBigEndianKey, AVLinearPCMIsFloatKey,
    AVNumberOfChannelsKey, AVSampleRateKey,
};
use objc2_core_audio_types::kAudioFormatLinearPCM;
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};

use crate::{
    Error, Result,
    files::{LocalFile, temporary_path},
};

/// What speech recognition works with.
const SAMPLE_RATE: f64 = 16_000.;
/// Quieter than this counts as silence on the level meter.
const FLOOR_DECIBELS: f32 = -50.;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recording {
    pub file: LocalFile,
    pub duration: Duration,
}

/// A recording in progress. Dropping it discards the audio.
pub struct Recorder {
    recorder: Retained<AVAudioRecorder>,
    finished: bool,
}

impl Recorder {
    /// Records 16-bit mono WAV, for at most `limit`. Needs the microphone permission; see
    /// [`crate::permissions`].
    pub fn start(limit: Option<Duration>) -> Result<Self> {
        activate(
            unsafe { AVAudioSessionCategoryPlayAndRecord },
            AVAudioSessionCategoryOptions::DefaultToSpeaker,
        )?;
        let url = file_url(&temporary_path("recording.wav")?)?;
        let settings: Retained<NSDictionary<NSString, _>> = unsafe {
            let keys = [
                AVFormatIDKey,
                AVSampleRateKey,
                AVNumberOfChannelsKey,
                AVLinearPCMBitDepthKey,
                AVLinearPCMIsBigEndianKey,
                AVLinearPCMIsFloatKey,
            ]
            .map(|key| key.expect("AVFAudio exports its setting keys"));
            NSDictionary::from_retained_objects(
                &keys,
                &[
                    NSNumber::new_u32(kAudioFormatLinearPCM).into(),
                    NSNumber::new_f64(SAMPLE_RATE).into(),
                    NSNumber::new_u32(1).into(),
                    NSNumber::new_u32(16).into(),
                    NSNumber::new_bool(false).into(),
                    NSNumber::new_bool(false).into(),
                ],
            )
        };
        let recorder = unsafe {
            AVAudioRecorder::initWithURL_settings_error(AVAudioRecorder::alloc(), &url, &settings)
        }
        .map_err(|error| Error::from(&*error))?;
        let this = Self {
            recorder,
            finished: false,
        };
        unsafe { this.recorder.setMeteringEnabled(true) };
        match limit {
            Some(limit) => {
                if !unsafe { this.recorder.recordForDuration(limit.as_secs_f64()) } {
                    return Err(Error::Unavailable("microphone"));
                }
            }
            None => this.resume()?,
        }
        Ok(this)
    }

    /// `false` while paused or interrupted, for example by a phone call.
    pub fn is_recording(&self) -> bool {
        unsafe { self.recorder.isRecording() }
    }

    pub fn pause(&self) {
        unsafe { self.recorder.pause() }
    }

    pub fn resume(&self) -> Result<()> {
        if unsafe { self.recorder.record() } {
            Ok(())
        } else {
            Err(Error::Unavailable("microphone"))
        }
    }

    pub fn elapsed(&self) -> Duration {
        seconds(unsafe { self.recorder.currentTime() })
    }

    /// Current loudness from 0 to 1.
    pub fn level(&self) -> f32 {
        unsafe {
            self.recorder.updateMeters();
            (1. - self.recorder.averagePowerForChannel(0) / FLOOR_DECIBELS).clamp(0., 1.)
        }
    }

    pub fn finish(mut self) -> Result<Recording> {
        let duration = self.elapsed();
        self.finished = true;
        unsafe { self.recorder.stop() };
        let path = unsafe { self.recorder.url() }
            .to_file_path()
            .ok_or_else(|| Error::System("invalid recording path".into()))?;
        Ok(Recording {
            file: LocalFile::from_path(path)?,
            duration,
        })
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        unsafe {
            self.recorder.stop();
            if !self.finished {
                self.recorder.deleteRecording();
            }
        }
        deactivate();
    }
}

/// Plays one file, even with the silent switch on. Dropping it stops playback.
pub struct Player {
    player: Retained<AVAudioPlayer>,
    _delegate: Retained<PlayerDelegate>,
}

impl Player {
    /// `on_finish` runs when playback reaches the end, not after `pause`.
    pub fn open(path: &Path, on_finish: impl Fn() + 'static) -> Result<Self> {
        let url = file_url(path)?;
        let player =
            unsafe { AVAudioPlayer::initWithContentsOfURL_error(AVAudioPlayer::alloc(), &url) }
                .map_err(|error| Error::from(&*error))?;
        let delegate = PlayerDelegate::new(Box::new(on_finish));
        unsafe { player.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
        Ok(Self {
            player,
            _delegate: delegate,
        })
    }

    pub fn play(&self) -> Result<()> {
        activate(
            unsafe { AVAudioSessionCategoryPlayback },
            AVAudioSessionCategoryOptions::empty(),
        )?;
        if unsafe { self.player.play() } {
            Ok(())
        } else {
            Err(Error::Unavailable("audio output"))
        }
    }

    pub fn pause(&self) {
        unsafe { self.player.pause() }
    }

    pub fn is_playing(&self) -> bool {
        unsafe { self.player.isPlaying() }
    }

    pub fn position(&self) -> Duration {
        seconds(unsafe { self.player.currentTime() })
    }

    pub fn seek(&self, position: Duration) {
        unsafe { self.player.setCurrentTime(position.as_secs_f64()) }
    }

    pub fn duration(&self) -> Duration {
        seconds(unsafe { self.player.duration() })
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        unsafe {
            self.player.setDelegate(None);
            self.player.stop();
        }
        deactivate();
    }
}

fn activate(
    category: Option<&'static AVAudioSessionCategory>,
    options: AVAudioSessionCategoryOptions,
) -> Result<()> {
    let (Some(category), Some(mode)) = (category, unsafe { AVAudioSessionModeDefault }) else {
        return Err(Error::Unavailable("audio"));
    };
    unsafe {
        let session = AVAudioSession::sharedInstance();
        session
            .setCategory_mode_options_error(category, mode, options)
            .and_then(|()| session.setActive_error(true))
    }
    .map_err(|error| Error::from(&*error))
}

/// Lets other apps resume their audio. iOS refuses while another recorder or
/// player is still running, which is exactly when it should stay active.
fn deactivate() {
    let _ = unsafe {
        AVAudioSession::sharedInstance().setActive_withOptions_error(
            false,
            AVAudioSessionSetActiveOptions::NotifyOthersOnDeactivation,
        )
    };
}

fn file_url(path: &Path) -> Result<Retained<NSURL>> {
    NSURL::from_file_path(path).ok_or_else(|| Error::System("invalid path".into()))
}

fn seconds(value: f64) -> Duration {
    Duration::try_from_secs_f64(value).unwrap_or_default()
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "TavcodePlayerDelegate"]
    #[ivars = Box<dyn Fn()>]
    struct PlayerDelegate;

    unsafe impl NSObjectProtocol for PlayerDelegate {}

    unsafe impl AVAudioPlayerDelegate for PlayerDelegate {
        #[unsafe(method(audioPlayerDidFinishPlaying:successfully:))]
        unsafe fn did_finish(&self, _player: &AVAudioPlayer, _successfully: bool) {
            (self.ivars())();
        }
    }
);

impl PlayerDelegate {
    fn new(on_finish: Box<dyn Fn()>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(on_finish);
        unsafe { msg_send![super(this), init] }
    }
}
