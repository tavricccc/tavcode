//! Plays one video file inside the preview. Windows decodes it and hands over each picture.

use crate::audio::AudioPlayer;
use gpui::{RenderImage, Window};
use std::sync::{Arc, Mutex};

/// A video on another device is fetched whole, up to the same size as on the web.
pub const MAX_REMOTE_BYTES: u64 = 64 * 1024 * 1024;

pub enum VideoFile {
    Local(String),
    Bytes(Vec<u8>),
}

type Picture = Arc<Mutex<Option<Arc<RenderImage>>>>;

pub struct VideoPlayer {
    pub sound: AudioPlayer,
    newest: Picture,
    shown: Mutex<Option<Arc<RenderImage>>>,
}

impl std::fmt::Debug for VideoPlayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("VideoPlayer").field(&self.sound).finish()
    }
}

impl VideoPlayer {
    /// The picture to draw now. The one it replaces gives its graphics memory back.
    pub fn picture(&self, window: &mut Window) -> Option<Arc<RenderImage>> {
        let newest = self.newest.lock().unwrap().clone();
        let mut shown = self.shown.lock().unwrap();
        if *shown != newest
            && let Some(old) = std::mem::replace(&mut *shown, newest.clone())
        {
            let _ = window.drop_image(old);
        }
        newest
    }

    #[cfg(not(windows))]
    pub fn open(_file: VideoFile, _mime: &str) -> Result<Self, String> {
        Err("這個平台不支援影片預覽".into())
    }
}

#[cfg(windows)]
mod pictures {
    use super::*;
    use crate::audio::source_of;
    use std::time::{Duration, Instant};
    use windows::{
        Foundation::TypedEventHandler,
        Graphics::DirectX::Direct3D11::IDirect3DSurface,
        Media::{Core::MediaSource, Playback::MediaPlayer},
        Storage::{FileAccessMode, Streams::FileRandomAccessStream},
        Win32::{
            Foundation::HMODULE,
            Graphics::{
                Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
                Direct3D11::*,
                Dxgi::{Common::*, IDXGISurface},
            },
            System::WinRT::Direct3D11::CreateDirect3D11SurfaceFromDXGISurface,
        },
        core::{HSTRING, Interface, Result},
    };

    /// Wider pictures are scaled down. The panel is rarely wider than this.
    const MAX_WIDTH: u32 = 1280;

    impl VideoPlayer {
        pub fn open(file: VideoFile, mime: &str) -> std::result::Result<Self, String> {
            let newest = Picture::default();
            let source = || -> Result<MediaSource> {
                match &file {
                    VideoFile::Bytes(bytes) => source_of(bytes, mime),
                    VideoFile::Local(path) => {
                        let path = path.trim_start_matches(r"\\?\").replace('/', "\\");
                        let stream =
                            FileRandomAccessStream::OpenAsync(&HSTRING::from(path), FileAccessMode::Read)?.join()?;
                        MediaSource::CreateFromStream(&stream, &HSTRING::from(mime))
                    }
                }
            };
            let into = newest.clone();
            let sound = AudioPlayer::start(source, |player| {
                player.SetIsVideoFrameServerEnabled(true)?;
                let screen = Mutex::new(None);
                player.VideoFrameAvailable(&TypedEventHandler::new(move |player: windows::core::Ref<MediaPlayer>, _| {
                    let picture = copy_picture(player.ok()?, &mut screen.lock().unwrap())?;
                    *into.lock().unwrap() = Some(picture);
                    Ok(())
                }))?;
                Ok(())
            })?;
            // Sound without a picture means Windows has no decoder for the video.
            let until = Instant::now() + Duration::from_secs(5);
            while newest.lock().unwrap().is_none() {
                if Instant::now() > until {
                    return Err("無法播放這種影片".into());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(Self { sound, newest, shown: Mutex::new(None) })
        }
    }

    /// Where Windows draws a picture, and a copy that can be read back.
    struct Screen {
        size: (u32, u32),
        context: ID3D11DeviceContext,
        drawn: ID3D11Texture2D,
        surface: IDirect3DSurface,
        readable: ID3D11Texture2D,
    }

    // SAFETY: Direct3D objects may be used from any thread. The context allows one thread at a
    // time, which the lock around `Screen` gives, and shares with the player under its own lock.
    unsafe impl Send for Screen {}

    fn copy_picture(player: &MediaPlayer, screen: &mut Option<Screen>) -> Result<Arc<RenderImage>> {
        let session = player.PlaybackSession()?;
        let size = fit(session.NaturalVideoWidth()?, session.NaturalVideoHeight()?);
        if screen.as_ref().is_none_or(|s| s.size != size) {
            *screen = Some(Screen::new(size)?);
        }
        let screen = screen.as_ref().unwrap();
        player.CopyFrameToVideoSurface(&screen.surface)?;
        let pixels = screen.read()?;
        let image = image::RgbaImage::from_raw(size.0, size.1, pixels).unwrap_or_default();
        Ok(Arc::new(RenderImage::new(vec![image::Frame::new(image)])))
    }

    pub(super) fn fit(width: u32, height: u32) -> (u32, u32) {
        let (width, height) = (width.max(1), height.max(1));
        let shown = width.min(MAX_WIDTH);
        (shown, ((height as u64 * shown as u64 / width as u64) as u32).max(1))
    }

    impl Screen {
        fn new(size: (u32, u32)) -> Result<Self> {
            let (device, context) =
                device(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| device(D3D_DRIVER_TYPE_WARP))?;
            // The player draws from its own threads.
            unsafe { let _ = context.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true); }
            let texture = |usage, bind: D3D11_BIND_FLAG, access: D3D11_CPU_ACCESS_FLAG| -> Result<ID3D11Texture2D> {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: size.0,
                    Height: size.1,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: usage,
                    BindFlags: bind.0 as u32,
                    CPUAccessFlags: access.0 as u32,
                    MiscFlags: 0,
                };
                let mut made = None;
                unsafe { device.CreateTexture2D(&desc, None, Some(&mut made))? };
                Ok(made.unwrap())
            };
            let drawn = texture(
                D3D11_USAGE_DEFAULT,
                D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE,
                D3D11_CPU_ACCESS_FLAG(0),
            )?;
            let readable = texture(D3D11_USAGE_STAGING, D3D11_BIND_FLAG(0), D3D11_CPU_ACCESS_READ)?;
            let surface =
                unsafe { CreateDirect3D11SurfaceFromDXGISurface(&drawn.cast::<IDXGISurface>()?)? }.cast()?;
            Ok(Self { size, context, drawn, surface, readable })
        }

        /// The picture as rows of blue, green, red and a solid alpha.
        fn read(&self) -> Result<Vec<u8>> {
            let row = self.size.0 as usize * 4;
            let mut pixels = Vec::with_capacity(row * self.size.1 as usize);
            unsafe {
                self.context.CopyResource(&self.readable, &self.drawn);
                let mut map = D3D11_MAPPED_SUBRESOURCE::default();
                self.context.Map(&self.readable, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
                for y in 0..self.size.1 as usize {
                    let start = (map.pData as *const u8).add(y * map.RowPitch as usize);
                    pixels.extend_from_slice(std::slice::from_raw_parts(start, row));
                }
                self.context.Unmap(&self.readable, 0);
            }
            pixels.iter_mut().skip(3).step_by(4).for_each(|alpha| *alpha = 255);
            Ok(pixels)
        }
    }

    fn device(kind: D3D_DRIVER_TYPE) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        Ok((device.unwrap(), context.unwrap()))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Two seconds, 64×48: red, then blue.
    const CLIP: &[u8] = include_bytes!("../assets/test/red-blue.mp4");

    fn colour(player: &VideoPlayer) -> [u8; 4] {
        let picture = player.newest.lock().unwrap().clone().unwrap();
        let bytes = picture.as_bytes(0).unwrap();
        assert_eq!(bytes.len(), 64 * 48 * 4);
        let middle = (24 * 64 + 32) * 4;
        bytes[middle..middle + 4].try_into().unwrap()
    }

    fn shows_red_then_blue(file: VideoFile) {
        let player = VideoPlayer::open(file, "video/mp4").unwrap();
        assert!((player.sound.state().duration - 2.0).abs() < 0.2, "{:?}", player.sound.state());
        let [b, _, r, a] = colour(&player);
        assert!(r > 200 && b < 60 && a == 255, "opens on the first picture: r {r} b {b} a {a}");
        assert!(!player.sound.state().playing);

        player.sound.seek(0.75);
        assert!(player.sound.moving());
        let until = Instant::now() + Duration::from_secs(5);
        while colour(&player)[0] < 200 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        let [b, _, r, _] = colour(&player);
        assert!(b > 200 && r < 60, "a jump while paused shows the new picture: r {r} b {b}");
    }

    #[test]
    fn plays_a_fetched_video() {
        shows_red_then_blue(VideoFile::Bytes(CLIP.to_vec()));
    }

    #[test]
    fn plays_a_video_from_the_disk() {
        let path = std::env::temp_dir().join(format!("tavcode 影片 {}.mp4", std::process::id()));
        std::fs::write(&path, CLIP).unwrap();
        shows_red_then_blue(VideoFile::Local(path.to_string_lossy().replace('\\', "/")));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn says_so_when_a_file_is_not_a_video() {
        assert!(VideoPlayer::open(VideoFile::Bytes(b"not a video".to_vec()), "video/mp4").is_err());
    }

    #[test]
    fn large_pictures_are_scaled_down() {
        assert_eq!(pictures::fit(3840, 2160), (1280, 720));
        assert_eq!(pictures::fit(64, 48), (64, 48));
    }
}
