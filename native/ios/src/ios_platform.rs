//! `tavcode_client_ui::platform::Platform` implementation backed by `tavcode-ios-system`.

use anyhow::{Result, anyhow};
use futures_util::StreamExt;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tavcode_client_core::media::Playback;
use tavcode_client_ui::platform::{Feature, Haptic, LocalReply, MediaPlayer, Platform, Recorder, TextAction};
use tavcode_ios_system::{
    audio, edit_menu, files, keychain, notifications, permissions,
    share::{self, Anchor, ShareItem},
    viewer,
};

const KEYCHAIN_SERVICE: &str = "dev.tav.tavcode.tokens";

/// A tap on an older notification only opens the app.
const REMEMBERED_NOTICES: usize = 50;

type OnClick = Box<dyn Fn() + Send>;

static NOTICES: Mutex<VecDeque<(String, OnClick)>> = Mutex::new(VecDeque::new());

/// Follows taps on notifications. Call it before the first window opens.
pub fn watch_notifications(cx: &mut gpui::App) {
    let mut taps = match notifications::observe(|_| false) {
        Ok(taps) => taps,
        Err(error) => return eprintln!("could not follow notifications: {error}"),
    };
    cx.spawn(async move |_| {
        while let Some(tap) = taps.next().await {
            let notices = NOTICES.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((_, on_click)) = notices.iter().find(|(id, _)| *id == tap.id) {
                on_click();
            }
        }
    })
    .detach();
}

/// Writes away from the main thread, as a download can be large.
fn write_temporary(name: &str, bytes: Vec<u8>) -> LocalReply<Result<PathBuf>> {
    let path = files::temporary_path(name);
    let (tx, rx) = futures_channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(path.and_then(|path| std::fs::write(&path, bytes).map(|()| path)));
    });
    Box::pin(async move { Ok(rx.await??) })
}

struct VoiceRecorder(audio::Recorder);

impl Recorder for VoiceRecorder {
    fn finish(self: Box<Self>) -> Result<Vec<u8>> {
        let recording = self.0.finish().map_err(|e| anyhow!("{e}"))?;
        let bytes = std::fs::read(&recording.file.path)?;
        let _ = std::fs::remove_file(&recording.file.path);
        Ok(bytes)
    }

    fn cancel(self: Box<Self>) {}
}

struct AudioPlayer(Mutex<audio::Player>);

// SAFETY: AVAudioPlayer is not tied to a thread, and the lock keeps calls apart.
unsafe impl Send for AudioPlayer {}
unsafe impl Sync for AudioPlayer {}

impl AudioPlayer {
    fn player(&self) -> std::sync::MutexGuard<'_, audio::Player> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl std::fmt::Debug for AudioPlayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AudioPlayer")
    }
}

impl MediaPlayer for AudioPlayer {
    fn toggle(&self) {
        let player = self.player();
        if player.is_playing() {
            player.pause();
        } else if let Err(error) = player.play() {
            eprintln!("could not play audio: {error}");
        }
    }

    fn pause(&self) {
        self.player().pause();
    }

    fn seek(&self, share: f32) {
        let player = self.player();
        player.seek(player.duration().mul_f32(share.clamp(0.0, 1.0)));
    }

    fn state(&self) -> Playback {
        let player = self.player();
        Playback {
            playing: player.is_playing(),
            position: player.position().as_secs_f32(),
            duration: player.duration().as_secs_f32(),
        }
    }

    fn moving(&self) -> bool {
        self.player().is_playing()
    }
}

pub struct IosPlatform;

impl Platform for IosPlatform {
    fn supports(&self, feature: Feature) -> bool {
        matches!(
            feature,
            Feature::Notifications | Feature::Recording | Feature::AudioPreview | Feature::SystemViewer
        )
    }

    fn app_version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn data_dir(&self) -> PathBuf {
        let dir = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("Documents")
            .join("tavcode");
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    fn frame_drawn(&self) {
        tavcode_ios_system::frame_rate::boost();
    }

    fn reduce_motion(&self) -> bool {
        tavcode_ios_system::reduce_motion()
    }

    fn haptic(&self, haptic: Haptic) {
        use tavcode_ios_system::haptics::{self, Haptic as Felt};
        let felt = match haptic {
            Haptic::Selection => Felt::Selection,
            Haptic::Light => Felt::Light,
            Haptic::Medium => Felt::Medium,
            Haptic::Success => Felt::Success,
            Haptic::Warning => Felt::Warning,
            Haptic::Error => Felt::Error,
        };
        // A missed tap is not worth a message.
        let _ = haptics::play(felt);
    }

    fn open_url(&self, url: &str) -> Result<()> {
        tavcode_ios_system::url::open_web(url).map_err(|e| anyhow!("{e}"))
    }

    fn open_html(&self, file: &Path) -> Result<()> {
        viewer::show(file).map_err(|e| anyhow!("{e}"))
    }

    fn view_file(&self, name: &str, bytes: Vec<u8>) -> LocalReply<Result<()>> {
        let written = write_temporary(name, bytes);
        Box::pin(async move { viewer::show(&written.await?).map_err(|e| anyhow!("{e}")) })
    }

    /// The share sheet can save to Files and Photos, and says itself what it did.
    fn save_file(&self, name: &str, bytes: Vec<u8>) -> LocalReply<Result<Option<PathBuf>>> {
        let written = write_temporary(name, bytes);
        Box::pin(async move {
            share::share(&[ShareItem::File(written.await?)], None).await.map_err(|e| anyhow!("{e}"))?;
            Ok(None)
        })
    }

    fn pick_file(&self, _kind: &str, extensions: &[&str]) -> LocalReply<Result<Option<PathBuf>>> {
        use tavcode_ios_system::picker;
        let options = picker::FileOptions {
            extensions: extensions.iter().map(|e| e.to_string()).collect(),
            ..Default::default()
        };
        Box::pin(async move {
            let files = picker::pick_files(options).await.map_err(|e| anyhow!("{e}"))?;
            Ok(files.into_iter().next().map(|file| file.path))
        })
    }

    fn watch_network(&self, changed: Box<dyn Fn()>) -> Option<Box<dyn std::any::Any>> {
        Some(Box::new(tavcode_ios_system::network::Monitor::start(changed)?))
    }

    fn prepare_notifications(&self) {
        notifications::prompt();
    }

    fn notify(&self, title: &str, body: &str, on_click: OnClick) -> Result<()> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = format!("notice-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let mut notices = NOTICES.lock().unwrap_or_else(|e| e.into_inner());
        if notices.len() == REMEMBERED_NOTICES {
            notices.pop_front();
        }
        notices.push_back((id.clone(), on_click));
        notifications::post_detached(&notifications::Notification {
            id,
            title: title.into(),
            body: body.into(),
            sound: true,
            ..Default::default()
        });
        Ok(())
    }

    fn has_text_menu(&self) -> bool {
        true
    }

    fn text_menu(
        &self,
        area: gpui::Bounds<gpui::Pixels>,
        actions: Vec<TextAction>,
        text: String,
    ) -> LocalReply<Option<TextAction>> {
        let anchor = Anchor {
            x: area.origin.x.into(),
            y: area.origin.y.into(),
            width: area.size.width.into(),
            height: area.size.height.into(),
        };
        Box::pin(async move {
            let titles: Vec<_> = actions.iter().map(|action| action.title()).collect();
            match edit_menu::show(&titles, &text, anchor).await {
                Ok(chosen) => chosen.and_then(|index| actions.get(index).copied()),
                Err(error) => {
                    eprintln!("could not show the text menu: {error}");
                    None
                }
            }
        })
    }

    fn ask_microphone(&self) -> Option<LocalReply<bool>> {
        permissions::microphone().is_none().then(|| -> LocalReply<bool> {
            Box::pin(async { permissions::request(permissions::Permission::Microphone).await.is_ok() })
        })
    }

    fn start_recording(&self, limit: Option<u64>) -> Result<Box<dyn Recorder>> {
        if permissions::microphone() != Some(true) {
            return Err(anyhow!("請到 iPhone 的「設定」允許 tavcode 使用麥克風"));
        }
        let recorder = audio::Recorder::start(limit.map(Duration::from_secs)).map_err(|e| anyhow!("{e}"))?;
        Ok(Box::new(VoiceRecorder(recorder)))
    }

    fn open_audio(&self, bytes: &[u8], mime: &str) -> Result<Box<dyn MediaPlayer>, String> {
        // The system recognises the format by the extension.
        let extension = mime.rsplit('/').next().unwrap_or_default().trim_start_matches("x-");
        let path = files::temporary_path(&format!("audio.{extension}")).map_err(|e| e.to_string())?;
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
        let player = audio::Player::open(&path, || {}).map_err(|_| "這台裝置無法播放這種音訊".to_string())?;
        Ok(Box::new(AudioPlayer(Mutex::new(player))))
    }

    fn has_photo_picker(&self) -> bool { true }

    fn choose_attachments(&self, photos: bool) -> LocalReply<Result<Vec<PathBuf>>> {
        use tavcode_ios_system::picker;
        Box::pin(async move {
            let files = if photos {
                picker::pick_photos(picker::PhotoOptions { limit: 10, videos: true }).await
            } else {
                picker::pick_files(picker::FileOptions { multiple: true, ..Default::default() }).await
            }.map_err(|e| anyhow!("{e}"))?;
            Ok(files.into_iter().map(|file| file.path).collect())
        })
    }

    fn pairing_scanner(&self) -> Option<LocalReply<Result<Option<String>>>> {
        use tavcode_ios_system::qr;
        Some(Box::pin(async {
            qr::scan(qr::ScannerText {
                hint: "對準電腦上的配對 QR Code".into(),
                cancel: "取消".into(),
            }).await.map_err(|e| anyhow!("{e}"))
        }))
    }

    fn load_credential(&self, origin: &str) -> Result<Option<String>> {
        let bytes = keychain::get(KEYCHAIN_SERVICE, origin).map_err(|e| anyhow!("{e}"))?;
        match bytes {
            Some(raw) => Ok(Some(String::from_utf8(raw)?)),
            None => Ok(None),
        }
    }

    fn save_credential(&self, origin: &str, token: &str) -> Result<()> {
        keychain::set(KEYCHAIN_SERVICE, origin, token.as_bytes()).map_err(|e| anyhow!("{e}"))
    }

    fn delete_credential(&self, origin: &str) -> Result<()> {
        keychain::delete(KEYCHAIN_SERVICE, origin).map_err(|e| anyhow!("{e}"))
    }
}
