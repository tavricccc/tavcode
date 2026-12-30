//! One runnable check per system feature. Each returns a line for the screen.

use std::{
    fs::File,
    io::{self, Read},
    path::PathBuf,
    time::Duration,
};

use futures_channel::mpsc;
use futures_util::StreamExt;
use gpui::AsyncApp;
use tavcode_ios_system::{
    Error, Result,
    audio::{Player, Recorder},
    files::{self, LocalFile},
    haptics::{self, Haptic},
    keychain,
    notifications::{self, Notification},
    pasteboard,
    permissions::{self, Permission},
    picker::{self, FileOptions, PhotoOptions},
    qr::{self, ScannerText},
    share::{self, ShareItem},
    url,
};

/// Encodes [`QR_TEXT`].
const QR_IMAGE: &[u8] = include_bytes!("../assets/qr-sample.png");
const QR_TEXT: &str = "tavcode-qr-sample";
const RECORDING_LENGTH: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Feature {
    Keychain,
    Files,
    Photos,
    Camera,
    Save,
    Share,
    Url,
    Scan,
    DecodeQr,
    Audio,
    Images,
    Notify,
    Haptics,
}

impl Feature {
    pub const ALL: [Self; 13] = [
        Self::Keychain,
        Self::Files,
        Self::Photos,
        Self::Camera,
        Self::Save,
        Self::Share,
        Self::Url,
        Self::Scan,
        Self::DecodeQr,
        Self::Audio,
        Self::Images,
        Self::Notify,
        Self::Haptics,
    ];

    /// Identifies the feature to the UI tests.
    pub fn key(self) -> &'static str {
        match self {
            Self::Keychain => "keychain",
            Self::Files => "files",
            Self::Photos => "photos",
            Self::Camera => "camera",
            Self::Save => "save",
            Self::Share => "share",
            Self::Url => "url",
            Self::Scan => "scan",
            Self::DecodeQr => "decode_qr",
            Self::Audio => "audio",
            Self::Images => "images",
            Self::Notify => "notify",
            Self::Haptics => "haptics",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Keychain => "鑰匙圈",
            Self::Files => "選擇檔案",
            Self::Photos => "選擇照片",
            Self::Camera => "拍照",
            Self::Save => "儲存檔案",
            Self::Share => "分享",
            Self::Url => "開啟網址",
            Self::Scan => "掃描 QR Code",
            Self::DecodeQr => "讀取圖片中的 QR Code",
            Self::Audio => "錄音並播放",
            Self::Images => "圖片剪貼簿",
            Self::Notify => "通知",
            Self::Haptics => "觸覺回饋",
        }
    }

    pub async fn run(self, cx: &AsyncApp) -> Result<String> {
        match self {
            Self::Keychain => check_keychain(),
            Self::Files => {
                let options = FileOptions {
                    multiple: true,
                    ..Default::default()
                };
                describe(picker::pick_files(options).await?)
            }
            Self::Photos => {
                let options = PhotoOptions {
                    limit: 5,
                    videos: true,
                };
                describe(picker::pick_photos(options).await?)
            }
            Self::Camera => describe(picker::take_photo().await?.into_iter().collect()),
            Self::Save => Ok(done(picker::save_files(&[sample_text()?]).await?)),
            Self::Share => Ok(done(
                share::share(&[ShareItem::File(sample_text()?)], None).await?,
            )),
            Self::Url => Ok(done(url::open("https://example.com").await?)),
            Self::Scan => {
                let text = ScannerText {
                    hint: "對準電腦上的 QR Code".into(),
                    cancel: "取消".into(),
                };
                Ok(qr::scan(text).await?.unwrap_or_else(|| "已取消".into()))
            }
            Self::DecodeQr => {
                let codes = qr::decode_image(&sample_image()?)?;
                expect(codes == [QR_TEXT], "QR Code 內容不符")?;
                Ok(codes.join("、"))
            }
            Self::Audio => check_audio(cx).await,
            Self::Images => check_images(),
            Self::Notify => check_notification().await,
            Self::Haptics => {
                haptics::play(Haptic::Success)?;
                Ok("已觸發".into())
            }
        }
    }
}

fn check_keychain() -> Result<String> {
    const SERVICE: &str = "dev.tav.tavcode.check";
    const ACCOUNT: &str = "sample";
    keychain::set(SERVICE, ACCOUNT, b"first")?;
    keychain::set(SERVICE, ACCOUNT, "第二次".as_bytes())?;
    let stored = keychain::get(SERVICE, ACCOUNT)?;
    expect(
        stored.as_deref() == Some("第二次".as_bytes()),
        "讀回內容不符",
    )?;
    keychain::delete(SERVICE, ACCOUNT)?;
    expect(keychain::get(SERVICE, ACCOUNT)?.is_none(), "刪除後仍讀得到")?;
    Ok("寫入、更新、讀取、刪除正常".into())
}

async fn check_audio(cx: &AsyncApp) -> Result<String> {
    permissions::request(Permission::Microphone).await?;
    let recorder = Recorder::start(None)?;
    cx.background_executor().timer(RECORDING_LENGTH).await;
    let level = recorder.level();
    let recording = recorder.finish()?;
    let (finished, mut ended) = mpsc::unbounded();
    let player = Player::open(&recording.file.path, move || {
        // The check ended early if nobody is waiting.
        let _ = finished.unbounded_send(());
    })?;
    player.play()?;
    ended.next().await;
    Ok(format!(
        "錄了 {:.1} 秒、{}，音量 {:.0}%，已播完 {:.1} 秒",
        recording.duration.as_secs_f32(),
        size(recording.file.size),
        level * 100.,
        player.duration().as_secs_f32(),
    ))
}

fn check_images() -> Result<String> {
    pasteboard::write_image(&sample_image()?)?;
    expect(pasteboard::has_image(), "剪貼簿沒有圖片")?;
    let image =
        pasteboard::read_image()?.ok_or_else(|| Error::System("讀不到剪貼簿的圖片".into()))?;
    expect(std::fs::read(&image.path)? == QR_IMAGE, "圖片內容改變了")?;
    describe(vec![image])
}

async fn check_notification() -> Result<String> {
    if !notifications::request_authorization().await? {
        return Ok("未允許通知".into());
    }
    notifications::set_badge(1).await?;
    notifications::post(Notification {
        id: "sample".into(),
        title: "tavcode".into(),
        body: "這是一則測試通知".into(),
        group: None,
        sound: true,
        payload: "thread-sample".into(),
        delay: Duration::from_secs(1),
    })
    .await?;
    Ok("已送出".into())
}

fn sample_image() -> Result<PathBuf> {
    let path = files::temporary_path("qr.png")?;
    std::fs::write(&path, QR_IMAGE)?;
    Ok(path)
}

fn sample_text() -> Result<PathBuf> {
    let path = files::temporary_path("tavcode 測試.txt")?;
    std::fs::write(&path, "這是 tavcode 的測試檔案。\n")?;
    Ok(path)
}

fn describe(files: Vec<LocalFile>) -> Result<String> {
    if files.is_empty() {
        return Ok("已取消".into());
    }
    let lines = files
        .iter()
        .map(|file| {
            expect(stream_length(file)? == file.size, "檔案讀取不完整")?;
            Ok(format!("{}（{}）", file.name, size(file.size)))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(lines.join("、"))
}

/// Reads in small pieces, the way an upload would.
fn stream_length(file: &LocalFile) -> io::Result<u64> {
    let mut source = File::open(&file.path)?;
    let mut buffer = vec![0; 64 * 1024];
    let mut total = 0;
    loop {
        match source.read(&mut buffer)? {
            0 => return Ok(total),
            read => total += read as u64,
        }
    }
}

fn expect(condition: bool, message: &str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(Error::System(message.into()))
    }
}

fn done(completed: bool) -> String {
    if completed { "完成" } else { "已取消" }.into()
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.0} KB", bytes as f64 / 1024.),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.),
    }
}
